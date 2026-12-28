//! Guesses how a word sounds that no list has, letter by letter, with the tiny network that comes with the KittenTTS voices
//! (PeterReid/graphemes_to_phonemes_en_us, a BART of one layer, Apache-2.0). Small enough to need no library.

use std::path::Path;

const D: usize = 128;
/// The longest word it takes, with its start and end marks.
const MOST: usize = 64;

pub struct Guess {
    tensors: std::collections::HashMap<String, Vec<f32>>,
    letters: Vec<char>,
    sounds: Vec<char>,
}

impl Guess {
    pub fn open(folder: &Path) -> Option<Self> {
        let config: serde_json::Value = serde_json::from_slice(&std::fs::read(folder.join("config.json")).ok()?).ok()?;
        let chars = |k: &str| Some(config[k].as_str()?.chars().collect::<Vec<_>>());
        let all = std::fs::read(folder.join("model.safetensors")).ok()?;
        let head = u64::from_le_bytes(all.get(..8)?.try_into().ok()?) as usize;
        let table: serde_json::Map<String, serde_json::Value> = serde_json::from_slice(all.get(8..8 + head)?).ok()?;
        let tensors = table
            .iter()
            .filter(|(k, _)| *k != "__metadata__")
            .map(|(k, v)| {
                let at = |i: usize| Some(8 + head + v["data_offsets"][i].as_u64()? as usize);
                let bytes = all.get(at(0)?..at(1)?)?;
                Some((k.clone(), bytes.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect()))
            })
            .collect::<Option<_>>()?;
        Some(Self { tensors, letters: chars("grapheme_chars")?, sounds: chars("phoneme_chars")? })
    }

    pub fn say(&self, word: &str) -> String {
        let ids: Vec<usize> = word.chars().filter_map(|c| self.letters.iter().skip(4).position(|&l| l == c).map(|i| i + 4)).collect();
        ids.chunks(MOST - 2).map(|part| self.part(part)).collect()
    }

    fn part(&self, letters: &[usize]) -> String {
        let ids: Vec<usize> = [&[1], letters, &[2]].concat();
        let seen = self.layer("encoder", self.start("encoder", &ids), None);
        let (mut said, mut out) = (vec![1usize], String::new());
        while said.len() < MOST {
            let x = self.layer("decoder", self.start("decoder", &said), Some(&seen));
            let last = &x[x.len() - D..];
            let (table, bias) = (self.t("model.shared.weight"), self.t("final_logits_bias"));
            let score = |i: usize| dot(&table[i * D..(i + 1) * D], last) + bias[i];
            let best = (0..bias.len()).max_by(|&a, &b| score(a).total_cmp(&score(b))).unwrap_or(2);
            if best == 2 {
                break;
            }
            said.push(best);
            out.extend(self.sounds.get(best).filter(|_| best > 3));
        }
        out
    }

    fn t(&self, name: &str) -> &[f32] {
        self.tensors.get(name).map_or(&[], |v| v)
    }

    fn start(&self, side: &str, ids: &[usize]) -> Vec<f32> {
        let (table, place) = (self.t("model.shared.weight"), self.t(&format!("model.{side}.embed_positions.weight")));
        // Places start at the third row, as in every BART.
        let mut x: Vec<f32> = ids.iter().enumerate().flat_map(|(i, &id)| (0..D).map(move |k| table[id * D + k] + place[(i + 2) * D + k])).collect();
        self.level(&format!("model.{side}.layernorm_embedding"), &mut x);
        x
    }

    fn layer(&self, side: &str, x: Vec<f32>, other: Option<&[f32]>) -> Vec<f32> {
        let name = format!("model.{side}.layers.0");
        let mut x = self.look(&format!("{name}.self_attn"), &x, &x, other.is_some());
        self.level(&format!("{name}.self_attn_layer_norm"), &mut x);
        if let Some(o) = other {
            x = self.look(&format!("{name}.encoder_attn"), &x, o, false);
            self.level(&format!("{name}.encoder_attn_layer_norm"), &mut x);
        }
        let mut wide = self.mul(&format!("{name}.fc1"), &x);
        wide.iter_mut().for_each(|v| *v *= 0.5 * (1.0 + erf(*v / std::f32::consts::SQRT_2)));
        let add = self.mul(&format!("{name}.fc2"), &wide);
        x.iter_mut().zip(add).for_each(|(a, b)| *a += b);
        self.level(&format!("{name}.final_layer_norm"), &mut x);
        x
    }

    /// Attention with one head, added to what came in.
    fn look(&self, name: &str, x: &[f32], at: &[f32], only_back: bool) -> Vec<f32> {
        let (q, k, v) = (self.mul(&format!("{name}.q_proj"), x), self.mul(&format!("{name}.k_proj"), at), self.mul(&format!("{name}.v_proj"), at));
        let mut mix = vec![0.0; x.len()];
        for (i, (q, out)) in q.chunks(D).zip(mix.chunks_mut(D)).enumerate() {
            let seen = if only_back { i + 1 } else { k.len() / D };
            let mut w: Vec<f32> = k.chunks(D).take(seen).map(|k| dot(q, k) / (D as f32).sqrt()).collect();
            let top = w.iter().copied().fold(f32::MIN, f32::max);
            w.iter_mut().for_each(|s| *s = (*s - top).exp());
            let sum: f32 = w.iter().sum();
            for (w, v) in w.iter().zip(v.chunks(D)) {
                out.iter_mut().zip(v).for_each(|(o, v)| *o += v * w / sum);
            }
        }
        self.mul(&format!("{name}.out_proj"), &mix).iter().zip(x).map(|(a, b)| a + b).collect()
    }

    fn mul(&self, name: &str, x: &[f32]) -> Vec<f32> {
        let (w, b) = (self.t(&format!("{name}.weight")), self.t(&format!("{name}.bias")));
        let wide = w.len() / b.len().max(1);
        x.chunks(wide).flat_map(|row| w.chunks(wide).zip(b).map(move |(w, b)| dot(w, row) + b)).collect()
    }

    fn level(&self, name: &str, x: &mut [f32]) {
        let (w, b) = (self.t(&format!("{name}.weight")), self.t(&format!("{name}.bias")));
        for row in x.chunks_mut(D) {
            let mean = row.iter().sum::<f32>() / D as f32;
            let spread = (row.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / D as f32 + 1e-5).sqrt();
            row.iter_mut().zip(w.iter().zip(b)).for_each(|(v, (w, b))| *v = (*v - mean) / spread * w + b);
        }
    }
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

fn erf(x: f32) -> f32 {
    let t = 1.0 / (1.0 + 0.3275911 * x.abs());
    let y = 1.0 - ((((1.061405429 * t - 1.453152027) * t + 1.421413741) * t - 0.284496736) * t + 0.254829592) * t * (-x * x).exp();
    y.copysign(x)
}
