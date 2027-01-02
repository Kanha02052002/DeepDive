# Puts a ready-made DeepDive together: the two programs, the small model, llama.cpp and the voices, in one zip.
#   powershell -File tools\package.ps1 -Programs app\target\release -Out dist [-Cache folder]
# Only what is listed here goes in, and every download is checked against a fixed SHA-256.
param([Parameter(Mandatory)][string]$Programs, [Parameter(Mandatory)][string]$Out, [string]$Cache = "$Out\cache")
$ErrorActionPreference = 'Stop'; $ProgressPreference = 'SilentlyContinue'
$root = Split-Path $PSScriptRoot
New-Item -ItemType Directory -Force $Out, $Cache | Out-Null
$Out = (Resolve-Path $Out).Path; $Cache = (Resolve-Path $Cache).Path
$app = "$Out\DeepDive"
if (Test-Path $app) { throw "$app is there already. Choose an empty folder." }

function Get-Checked($url, $sha) {
    $file = "$Cache\$sha"
    if (-not (Test-Path $file)) {
        & curl.exe -sSfL --retry 4 -o "$file.part" $url
        if ($LASTEXITCODE) { throw "Could not download $url" }
        Move-Item "$file.part" $file
    }
    if ((Get-FileHash $file -Algorithm SHA256).Hash -ne $sha) { throw "Wrong checksum: $url" }
    $file
}
function Add-File($from, $to) { New-Item -ItemType Directory -Force (Split-Path "$app\$to") | Out-Null; Copy-Item $from "$app\$to" }
function Open-Zip($file, $name) { $to = "$Out\$name"; Copy-Item $file "$to.zip"; Expand-Archive "$to.zip" $to -Force; Remove-Item "$to.zip"; $to }

foreach ($p in 'deepdive-app.exe', 'deepdive.exe') { Add-File "$Programs\$p" $p }
Copy-Item "$root\skills" "$app\skills" -Recurse
Add-File "$root\LICENSE" 'LICENSE.txt'
Add-File "$root\tools\START-HERE.txt" 'START-HERE.txt'
New-Item -ItemType Directory "$app\licences" | Out-Null
Copy-Item "$root\voices\licences\*" "$app\licences"

# the small model and the program that runs it
Add-File (Get-Checked 'https://huggingface.co/unsloth/Qwen3.5-2B-GGUF/resolve/f6d5376be1edb4d416d56da11e5397a961aca8ae/Qwen3.5-2B-Q4_K_M.gguf' 'aaf42c8b7c3cab2bf3d69c355048d4a0ee9973d48f16c731c0520ee914699223') 'models\Qwen3.5-2B-Q4_K_M.gguf'
Add-File (Get-Checked 'https://huggingface.co/Qwen/Qwen3.5-2B/resolve/15852e8c16360a2fea060d615a32b45270f8a8fc/LICENSE' 'bbedc3fda3305820b977265f01b8619d87570a6739de3a5582c3464840f1e57a') 'licences\qwen-apache-2.0.txt'
$llama = Open-Zip (Get-Checked 'https://github.com/ggml-org/llama.cpp/releases/download/b13368/llama-b13368-bin-win-vulkan-x64.zip' '77549767d85ad0fa04d8c5823394baad7b24ee032e2f444b065c65d51e125a07') 'llama'
New-Item -ItemType Directory "$app\runtime" | Out-Null
Copy-Item "$llama\*" "$app\runtime" -Recurse
Add-File (Get-Checked 'https://raw.githubusercontent.com/ggml-org/llama.cpp/b13368/LICENSE' '94f29bbed6a22c35b992c5c6ebf0e7c92f13b836b90f36f461c9cf2f0f1d010d') 'licences\llama.cpp-mit.txt'

# hearing: Whisper tiny.en
$hf = 'https://huggingface.co/onnx-community/whisper-tiny.en/resolve/794207fec2761281fe63a23a94b7e9f53a4efbc1'
Add-File (Get-Checked "$hf/onnx/encoder_model_int8.onnx" '21712ecbe2d1078eaa206b41218a6dff945eb9ac0854b55fd584e8bc88b20368') 'voices\whisper-tiny\encoder_model_int8.onnx'
Add-File (Get-Checked "$hf/onnx/decoder_model_merged_int8.onnx" 'c0592d0749413c960569e1c7fb806b060d5d18f3ebad4a95cbf9a77dc6e9be52') 'voices\whisper-tiny\decoder_model_merged_int8.onnx'
Add-File (Get-Checked "$hf/vocab.json" 'f6bd25a65e4e63ca31360e9fb11c7e4f9a391a78385d640acd814092dd6eee4f') 'voices\whisper-tiny\vocab.json'

# speaking: KittenTTS 2 Nano, and ONNX Runtime, which both use
$hf = 'https://huggingface.co/KittenML/kitten-tts-2-nano/resolve/0843ae614780b04e4260c91b601e374c4b81250d'; $k = 'voices\kitten-nano'
Add-File (Get-Checked "$hf/kitten_tts_2_nano_en.onnx" '3a63a18b3f5cb1dbd99d7f53cb60fdb995e23a21e98d21f9f32d378668dab98e') "$k\kitten_tts_2_nano_en.onnx"
Add-File (Get-Checked "$hf/voices_en.npz" '8dd673489b0130f23dd32d8c8b7cd49cf454cad029eaa6f0cd8c0f386c374e3e') "$k\voices_en.npz"
Add-File (Get-Checked "$hf/vocab.json" 'f96ba7baac25095152c28d9d23bca33685cd7411aad802f9fb1c9a3d2b06d046') "$k\vocab.json"
Add-File (Get-Checked "$hf/g2p/g2p_bart_en_us/config.json" '8deb3537fb29c63cd9f20d75515ae06e4c92f1b6db0703a2d45bca95b33a53a4') "$k\g2p\g2p_bart_en_us\config.json"
Add-File (Get-Checked "$hf/g2p/g2p_bart_en_us/model.safetensors" 'dc4a02e62d4fcb4bb4097ecf00db89b8e1a12a549a52ab6adfbba220b80a55c5') "$k\g2p\g2p_bart_en_us\model.safetensors"
$onnx = Open-Zip (Get-Checked 'https://github.com/microsoft/onnxruntime/releases/download/v1.32.0/onnxruntime-win-x64-1.32.0.zip' 'aaa1d04fcf86bd31e84b90bc0cbde80e632bd0720dcc5d8ba05c4fe45c09d127') 'onnx'
Add-File (Get-ChildItem $onnx -Recurse -Filter onnxruntime.dll | Select-Object -First 1).FullName "$k\onnxruntime.dll"
# its word list is made from three public ones and must come out the same as the one that was tested
$misaki = Open-Zip (Get-Checked 'https://files.pythonhosted.org/packages/82/ec/0ee4110ddb54278b8f21c40a140370ae8f687036c4edf578316602697c56/misaki-0.9.4-py3-none-any.whl' '90e2eeb169786c014c429e5058d2ea6bcd02d651f2a24450ba6c9ffc0f8da15a') 'misaki'
& python "$root\voices\make_words.py" "$misaki\misaki\data\us_gold.json" "$misaki\misaki\data\us_silver.json" (Get-Checked "$hf/g2p/cmu_misaki_us.json" 'ae564e1a76df3501058a5ec99d135d016759c9475042fb6c3811374daee1ef04') "$app\$k\words.txt"
if ((Get-FileHash "$app\$k\words.txt").Hash -ne 'eb49bda366f6f5534ae4649a95f3065ba8786503370770cf66d23ed94acfec98') { throw 'The word list came out different.' }
Remove-Item $llama, $onnx, $misaki -Recurse -Force

# the model hardly gets smaller, so it is stored as it is and only the rest is compressed
$zip = "$Out\DeepDive-windows.zip"
& python "$root\tools\zip.py" $app $zip
if ($LASTEXITCODE) { throw 'Could not make the zip.' }
"$((Get-FileHash $zip).Hash.ToLower())  DeepDive-windows.zip" | Set-Content "$Out\DeepDive-windows.zip.sha256" -Encoding ascii
'{0:N0} MB' -f ((Get-Item $zip).Length / 1MB); Get-Content "$Out\DeepDive-windows.zip.sha256"
