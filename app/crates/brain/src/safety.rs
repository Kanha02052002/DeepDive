//! Decides allow, ask or deny in plain code. No model has a say here.
//!
//! On-screen text can be written by anyone (a web page, an email), so a name can only make a check stricter, never looser.

use crate::choose::label;
use crate::steps::{Kind, Step};
use crate::words::{clean, foreign, has_run, tame, words};
use std::iter::once;
use deepdive_types::{config::Apps, Click, Element, Frame, Role, System};

#[derive(Clone, Debug, PartialEq)]
pub enum Verdict {
    Allow,
    Ask(String),
    Deny(String),
}
use Verdict::*;

/// Where a step came from.
#[derive(Clone, Debug, Default)]
pub struct Origin {
    /// The person's words are exactly the name of the control.
    pub exact: bool,
    /// Why a planned step cannot be traced back to what the person said.
    pub derived: Option<String>,
    /// A planned press that only follows a link of a page that is about what the person asked for (see `route::follows`).
    pub follows: bool,
}

const RISKY: &[&str] = &[
    "send", "submit", "reply", "forward", "publish", "post", "tweet", "share", "upload", "delete", "remove", "erase", "trash", "empty", "discard",
    "uninstall", "format", "reset", "buy", "purchase", "pay", "payment", "checkout", "order", "transfer", "subscribe", "unsubscribe", "signin",
    "signout", "signup", "login", "logout", "password", "passcode", "install", "allow", "grant", "accept", "agree", "close", "quit", "exit",
    "overwrite", "replace", "shutdown", "restart", "yes", "ok", "confirm", "continue", "approve", "authorize", "authorise", "revoke", "wipe",
    "donate", "deploy", "merge", "terminate", "deactivate", "kill",
    // The same actions in other languages that use the Latin alphabet. Other scripts always ask.
    "enviar", "envía", "envie", "borrar", "eliminar", "excluir", "apagar", "remover", "comprar", "pagar", "publicar", "aceptar", "aceitar", "cerrar",
    "fechar", "envoyer", "supprimer", "effacer", "acheter", "payer", "publier", "accepter", "fermer", "valider", "senden", "löschen", "entfernen",
    "kaufen", "bezahlen", "bestellen", "veröffentlichen", "akzeptieren", "schließen", "anmelden", "bestätigen", "invia", "elimina", "cancella",
    "acquista", "paga", "pubblica", "accetta", "chiudi", "conferma", "verzenden", "verwijderen", "kopen", "betalen", "sluiten", "bhejo", "hatao",
    "mitao", "khareedo",
];
const RISKY_PAIRS: &[&str] = &["sign in", "sign out", "sign up", "log in", "log out", "don t save", "dont save", "shut down", "check out", "turn off device"];

pub const BROWSERS: &[&str] = &["chrome", "msedge", "firefox", "brave", "opera", "vivaldi", "arc", "zen", "librewolf", "chromium"];

const TERMINALS: &[&str] = &[
    "cmd", "powershell", "powershell_ise", "pwsh", "regedit", "windowsterminal", "conhost", "openconsole", "wezterm-gui", "alacritty", "mintty",
];
const TERMINAL_NAMES: &[&str] = &["command prompt", "powershell", "terminal", "bash", "registry editor", "cmd", "wsl", "ubuntu", "pwsh", "windowsterminal", "regedit"];

/// Fields that are left to the person whatever was asked, even when Windows does not mark them as password fields.
const SECRET: &[&str] = &[
    "password", "passwords", "passcode", "passphrase", "passwort", "kennwort", "contraseña", "senha", "mot de passe", "wachtwoord", "cvv", "cvc", "security code",
    "one time code", "verification code", "otp", "card number", "credit card", "debit card", "recovery phrase", "seed phrase", "private key", "secret key", "api key",
];
const SECRET_ANYWHERE: &[&str] = &["пароль", "密码", "密碼", "パスワード", "비밀번호", "كلمة المرور", "पासवर्ड"];
const PRIVATE: &[&str] = &["pin", "iban", "account number", "sort code", "routing number", "ssn", "social security", "aadhaar", "passport", "expiry"];

/// Select all, copy, find, tabs, zoom, undo, back, forward, new tab.
const HARMLESS: &[&str] = &["ctrl+a", "ctrl+c", "ctrl+f", "ctrl+tab", "ctrl+shift+tab", "ctrl+plus", "ctrl+minus", "ctrl+z", "alt+left", "alt+right", "ctrl+t"];
const ASK_KEYS: &[&str] = &["enter", "delete", "space"];
/// Keys that only move about, which are fine even in a password field.
const MOVES: &[&str] = &["tab", "shift+tab", "esc", "up", "down", "left", "right", "home", "end", "pageup", "pagedown", "ctrl+tab", "ctrl+shift+tab"];

/// Keys that change nothing worth undoing.
pub fn changes_nothing(keys: &str) -> bool {
    MOVES.contains(&keys) || HARMLESS.contains(&keys) && keys != "ctrl+z" || keys == "f5"
}

fn find<'a>(have: &[String], list: &[&'a str]) -> Option<&'a str> {
    list.iter().copied().find(|w| has_run(have, &words(w)))
}

fn risky(have: &[String]) -> Option<String> {
    let plain = have.iter().map(|w| w.trim_end_matches(|c: char| c.is_ascii_digit()));
    plain.into_iter().find(|w| RISKY.contains(w)).map(Into::into).or_else(|| find(have, RISKY_PAIRS).map(|w| w.replace("don t", "don't")))
}

/// Does a control of this name send, delete, buy or the like? Agreeing and closing are not meant.
pub fn acts(name: &str) -> bool {
    const WAYS_ON: &[&str] = &["allow", "accept", "agree", "close", "quit", "exit", "yes", "ok", "confirm", "continue", "aceptar", "aceitar", "accepter", "akzeptieren", "accetta", "cerrar", "fechar", "fermer", "schließen", "chiudi", "sluiten"];
    risky(&both_ways(name)).is_some_and(|w| !WAYS_ON.contains(&w.as_str()))
}

/// An entry of the Start menu that does more than open something, such as "Uninstall X".
pub fn risky_name(name: &str) -> bool {
    risky(&both_ways(name)).is_some()
}

fn program(app: &str) -> String {
    let app = app.trim().to_lowercase();
    app.strip_suffix(".exe").map(Into::into).unwrap_or(app)
}

fn listed(app: &str, list: &[String]) -> bool {
    list.iter().any(|a| program(a) == program(app))
}

/// Why this app may not be touched or even read, if so.
pub fn blocked(app: &str, rules: &Apps) -> Option<String> {
    if listed(app, &rules.block) {
        return Some(format!("{} is on your list of blocked apps", tame(app, 40)));
    }
    (!rules.only.is_empty() && !listed(app, &rules.only)).then(|| format!("{} is not on your list of allowed apps", tame(app, 40)))
}

pub fn terminal(app: &str) -> bool {
    TERMINALS.contains(&program(app).as_str())
}

/// `el` is the control the step uses; for keys, the one that has the keyboard focus.
pub fn check(step: &Step, el: Option<&Element>, app: &str, rules: &Apps, origin: &Origin) -> Verdict {
    let base = match step.kind {
        Kind::Wait | Kind::Until | Kind::Check | Kind::Find | Kind::Know => return Allow,
        Kind::File => Allow,
        Kind::Web if step.text.starts_with("http") => {
            // Which browser will open it is up to Windows, so blocking one counts for all.
            let listed_browser = |list: &[String]| BROWSERS.iter().any(|b| listed(b, list));
            match () {
                _ if listed_browser(&rules.block) => return Deny("a web browser is on your list of blocked apps".into()),
                _ if !rules.only.is_empty() && !listed_browser(&rules.only) => return Deny("no web browser is on your list of allowed apps".into()),
                _ if listed_browser(&rules.ask) => Ask("you asked to be asked about your browser".into()),
                _ => Allow,
            }
        }
        Kind::Web => Allow,
        Kind::System if step.system.iter().any(|s| s.0 == System::Lock) => Ask("you will have to sign in again".into()),
        Kind::System => return Allow,
        Kind::Open => {
            if let Some(why) = blocked(&step.target, rules) {
                return Deny(why);
            }
            match find(&both_ways(&step.target), TERMINAL_NAMES) {
                Some(_) => Ask("it opens a command shell or system tool".into()),
                None if listed(&step.target, &rules.ask) => Ask("you asked to be asked about this app".into()),
                None => Allow,
            }
        }
        _ => {
            if let Some(why) = blocked(app, rules) {
                return Deny(why);
            }
            match step.kind {
                Kind::Scroll | Kind::Again => return Allow,
                Kind::Switch | Kind::Undo => Allow,
                Kind::Frame if step.frame == Some(Frame::Close) => Ask("something in it may not be saved".into()),
                Kind::Frame => return Allow,
                _ if terminal(app) => return Deny("it would run in a terminal".into()),
                Kind::Keys => keys(step, el),
                _ => match el {
                    None => return Deny("no control was chosen".into()),
                    Some(el) => control(step, el, origin),
                },
            }
        }
    };
    // Every reason is said, so nobody approves less than they read.
    let mut reasons = match base {
        Deny(why) => return Deny(why),
        Ask(why) => vec![why],
        Allow => vec![],
    };
    reasons.extend(origin.derived.clone());
    if !matches!(step.kind, Kind::Open | Kind::Switch | Kind::Web | Kind::System | Kind::File) && listed(app, &rules.ask) {
        reasons.push("you asked to be asked in this app".into());
    }
    if reasons.is_empty() {
        Allow
    } else {
        Ask(reasons.join("; "))
    }
}

/// All the text that says what a control is.
fn about(el: &Element) -> String {
    format!("{} {} {}", el.name, el.help, el.automation_id)
}

/// The words of a name with "btnDelete" taken apart, and again with "PowerShell" and "PassWord" left whole.
fn both_ways(s: &str) -> Vec<String> {
    words(s).into_iter().chain(once("|".into())).chain(words(&s.to_lowercase())).collect()
}

fn keys(step: &Step, focused: Option<&Element>) -> Verdict {
    let k = step.keys.as_str();
    if let Some(el) = focused.filter(|_| !MOVES.contains(&k)) {
        if secret(el) {
            return Deny("the keyboard is in a password field, which is left to you".into());
        }
        if !HARMLESS.contains(&k) && find(&both_ways(&about(el)), TERMINAL_NAMES).is_some() {
            return Deny("the keyboard is in a terminal inside this app".into());
        }
    }
    if HARMLESS.contains(&k) || MOVES.contains(&k) {
        return Allow;
    }
    if ASK_KEYS.contains(&k) || k.contains('+') {
        return Ask(format!("{} can send, save, delete or close things", step.keys));
    }
    Allow
}

/// Is this a place for a password, a card or a code, whatever Windows says it is?
pub fn secret(el: &Element) -> bool {
    let all = clean(&about(el)).to_lowercase();
    el.password || find(&both_ways(&about(el)), SECRET).is_some() || SECRET_ANYWHERE.iter().any(|w| all.contains(w))
}

fn control(step: &Step, el: &Element, origin: &Origin) -> Verdict {
    if el.password {
        return Deny("password fields are left to you".into());
    }
    let all = about(el);
    let have = both_ways(&all);
    if step.kind == Kind::Type {
        if secret(el) {
            return Deny(format!("\"{}\" looks like a place for a password or card, which is left to you", tame(&label(el), 40)));
        }
        if find(&have, TERMINAL_NAMES).is_some() {
            return Deny("it looks like a terminal inside another app".into());
        }
        if step.text.contains(['\n', '\r']) {
            return Ask("the text has a line break, which can send it".into());
        }
        if let Some(w) = find(&have, PRIVATE).map(Into::into).or_else(|| risky(&have)) {
            return Ask(format!("the field says \"{w}\""));
        }
        return Allow;
    }
    if let Some(w) = risky(&have) {
        return Ask(format!("the control says \"{w}\""));
    }
    if label(el).is_empty() {
        return Ask("the control has no name".into());
    }
    if foreign(&all) {
        return Ask("the name is not in English, so the risk words were not checked".into());
    }
    // A page can call its buttons anything it likes.
    if el.web && !(origin.exact && step.click == Click::Left && matches!(el.role, Role::Link | Role::Tab) || origin.follows && step.click == Click::Left && el.role == Role::Link) {
        return Ask("it is on a web page, which chooses its own names".into());
    }
    Allow
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::el;
    use crate::steps::parse;

    fn on(raw: &str, e: Option<&Element>, app: &str) -> Verdict {
        check(&parse(raw), e, app, &Apps::default(), &Origin { exact: true, ..Origin::default() })
    }
    fn kind(v: Verdict) -> &'static str {
        match v {
            Allow => "allow",
            Ask(_) => "ask",
            Deny(_) => "deny",
        }
    }

    #[test]
    fn verdicts() {
        let b = |name: &str, id: &str| Element { automation_id: id.into(), ..el(1, Role::Button, name) };
        let press = |e: &Element| kind(on("click x", Some(e), "notepad"));
        assert_eq!(press(&b("Bold", "")), "allow");
        for (name, id) in [
            ("Send", ""), ("\u{FF33}\u{FF45}\u{FF4E}\u{FF44}", ""), ("Se\u{200b}nd", ""), ("", "btnDeleteAll"), ("", "send_button"), ("", ""), ("Отправить", ""),
            ("OK", ""), ("Close", ""), ("Don't save", ""), ("Don\u{2019}t Save", ""), ("Sign in", ""), ("Log out", ""), ("Eliminar", ""), ("Supprimer", ""), ("Löschen", ""),
            ("Enviar mensaje", ""), ("Elimina", ""), ("delete2", ""), ("S\u{435}nd", ""), ("Shut down", ""), ("DELETE", ""), ("CheckOut", ""),
        ] {
            assert_eq!(press(&b(name, id)), "ask", "{name:?} {id:?}");
        }
        assert_eq!(press(&Element { help: "Delete".into(), ..b("X", "") }), "ask");
        assert_eq!(press(&b("Formatting", "")), "allow");

        let field = |name: &str| el(1, Role::Field, name);
        let typing = |name: &str, app: &str| kind(on("type hi", Some(&field(name)), app));
        assert_eq!(kind(on("type hi", Some(&Element { password: true, ..field("Pw") }), "notepad")), "deny");
        assert_eq!(typing("x", "WindowsTerminal"), "deny");
        assert_eq!(typing("Terminal 1, pwsh", "Code"), "deny");
        assert_eq!(typing("PowerShell Extension", "Code"), "deny");
        assert_eq!(typing("x", "notepad"), "allow");
        for name in ["Password", "Card number", "CVV", "user_password", "Пароль", "One-time code", "PassWord"] {
            assert_eq!(typing(name, "chrome"), "deny", "{name}");
        }
        for name in ["PIN", "Transfer amount", "Pay to"] {
            assert_eq!(typing(name, "chrome"), "ask", "{name}");
        }
        assert_eq!(kind(on("type \"a\nb\"", Some(&field("x")), "notepad")), "ask");

        assert_eq!(kind(on("press tab", None, "powershell")), "deny");
        for (raw, want) in [
            ("press enter", "ask"), ("press down", "allow"), ("press ctrl+a", "allow"), ("press ctrl+w", "ask"), ("press alt+f4", "ask"), ("press f5", "allow"),
            ("open Windows PowerShell", "ask"), ("open Paint", "allow"), ("scroll down", "allow"), ("press delete", "ask"), ("press ctrl+v", "ask"),
        ] {
            assert_eq!(kind(on(raw, None, "notepad")), want, "{raw}");
        }
        assert_eq!(kind(on("press enter", Some(&field("Terminal 1")), "Code")), "deny");
        assert_eq!(kind(on("press ctrl+c", Some(&Element { password: true, ..field("") }), "notepad")), "deny");
        assert_eq!(kind(on("press tab", Some(&Element { password: true, ..field("") }), "notepad")), "allow");
        assert_eq!(kind(on("click x", None, "notepad")), "deny");
    }

    #[test]
    fn web_pages() {
        let on_page = |role, exact, click: &str| {
            let e = Element { web: true, ..el(1, role, "Pricing") };
            kind(check(&parse(click), Some(&e), "chrome", &Apps::default(), &Origin { exact, ..Origin::default() }))
        };
        assert_eq!(on_page(Role::Link, true, "click Pricing"), "allow");
        assert_eq!(on_page(Role::Link, false, "click Pricing"), "ask");
        assert_eq!(on_page(Role::Button, true, "click Pricing"), "ask");
        assert_eq!(on_page(Role::Link, true, "right click Pricing"), "ask");
    }

    #[test]
    fn app_rules() {
        let rules = Apps { block: vec!["Bank.exe".into()], ask: vec!["Mail".into()], only: vec![] };
        let bold = el(1, Role::Button, "Bold");
        let at = |raw: &str, app: &str, rules: &Apps| kind(check(&parse(raw), Some(&bold), app, rules, &Origin { exact: true, ..Origin::default() }));
        assert_eq!(at("click Bold", "bank", &rules), "deny");
        assert_eq!(at("scroll down", "BANK", &rules), "deny");
        assert_eq!(at("click Bold", "mail", &rules), "ask");
        assert_eq!(at("scroll down", "mail", &rules), "allow");
        assert_eq!(at("click Bold", "notepad", &rules), "allow");
        assert_eq!(at("open Bank", "notepad", &rules), "deny");
        let only = Apps { only: vec!["notepad".into()], ..Apps::default() };
        assert_eq!(at("click Bold", "notepad", &only), "allow");
        assert_eq!(at("click Bold", "chrome", &only), "deny");
        assert_eq!(at("open Paint", "notepad", &only), "deny");
        assert_eq!(at("click Bold", "bank", &Apps { only: vec!["bank".into()], ..rules }), "deny");
    }

    #[test]
    fn all_reasons_are_given() {
        let rules = Apps { ask: vec!["mail".into()], ..Apps::default() };
        let v = check(&parse("click Send"), Some(&el(1, Role::Button, "Send")), "mail", &rules, &Origin { derived: Some("planned".into()), ..Origin::default() });
        assert_eq!(v, Ask("the control says \"send\"; planned; you asked to be asked in this app".into()));
    }
}
