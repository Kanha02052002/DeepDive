//! Requests about places rather than controls: websites, web searches, folders and Windows settings pages.
//! All of it is plain matching, so "go to google" can never end up as a guess at some button on screen.

use crate::steps::{unquote, Kind, Step};
use crate::words::{lead, tail, tame, words};
use deepdive_types::safe_address;

struct Site {
    names: &'static [&'static str],
    home: &'static str,
    /// The address of a search, up to the words searched for.
    search: Option<&'static str>,
}

const fn site(names: &'static [&'static str], home: &'static str, search: &'static str) -> Site {
    Site { names, home, search: if search.is_empty() { None } else { Some(search) } }
}

/// The first name is the one shown.
const SITES: &[Site] = &[
    site(&["Google", "google search", "google.com", "google.co.in"], "https://www.google.com/", "https://www.google.com/search?q="),
    site(&["YouTube", "you tube", "youtube.com"], "https://www.youtube.com/", "https://www.youtube.com/results?search_query="),
    site(&["Google Maps", "maps", "map"], "https://www.google.com/maps", "https://www.google.com/maps/search/?api=1&query="),
    site(&["Google Images", "images"], "https://images.google.com/", "https://www.google.com/search?udm=2&q="),
    site(&["Google News"], "https://news.google.com/", "https://news.google.com/search?q="),
    site(&["Google Drive"], "https://drive.google.com/", "https://drive.google.com/drive/search?q="),
    site(&["Google Docs"], "https://docs.google.com/document/", ""),
    site(&["Google Sheets"], "https://docs.google.com/spreadsheets/", ""),
    site(&["Google Translate"], "https://translate.google.com/", "https://translate.google.com/?sl=auto&op=translate&text="),
    site(&["Google Calendar"], "https://calendar.google.com/", ""),
    site(&["Gmail", "google mail", "gmail.com"], "https://mail.google.com/", "https://mail.google.com/mail/#search/"),
    site(&["Bing", "bing.com"], "https://www.bing.com/", "https://www.bing.com/search?q="),
    site(&["DuckDuckGo", "duck duck go", "duckduckgo.com"], "https://duckduckgo.com/", "https://duckduckgo.com/?q="),
    site(&["Wikipedia", "wikipedia.org"], "https://www.wikipedia.org/", "https://en.wikipedia.org/w/index.php?search="),
    site(&["Amazon", "amazon.in"], "https://www.amazon.in/", "https://www.amazon.in/s?k="),
    site(&["Flipkart", "flipkart.com"], "https://www.flipkart.com/", "https://www.flipkart.com/search?q="),
    site(&["GitHub", "github.com"], "https://github.com/", "https://github.com/search?q="),
    site(&["Stack Overflow", "stackoverflow", "stackoverflow.com"], "https://stackoverflow.com/", "https://stackoverflow.com/search?q="),
    site(&["Hugging Face", "huggingface", "huggingface.co"], "https://huggingface.co/", "https://huggingface.co/search/full-text?q="),
    site(&["Reddit", "reddit.com"], "https://www.reddit.com/", "https://www.reddit.com/search/?q="),
    site(&["LinkedIn", "linkedin.com"], "https://www.linkedin.com/", "https://www.linkedin.com/search/results/all/?keywords="),
    site(&["Twitter", "x.com", "twitter.com"], "https://x.com/", "https://x.com/search?q="),
    site(&["Facebook", "facebook.com"], "https://www.facebook.com/", ""),
    site(&["Instagram", "instagram.com"], "https://www.instagram.com/", ""),
    site(&["WhatsApp", "whatsapp web", "web.whatsapp.com"], "https://web.whatsapp.com/", ""),
    site(&["Netflix", "netflix.com"], "https://www.netflix.com/", "https://www.netflix.com/search?q="),
    site(&["Spotify"], "https://open.spotify.com/", "https://open.spotify.com/search/"),
    site(&["ChatGPT", "chat gpt"], "https://chatgpt.com/", ""),
    site(&["Claude"], "https://claude.ai/", ""),
    site(&["IRCTC"], "https://www.irctc.co.in/", ""),
    site(&["NTES"], "https://enquiry.indianrail.gov.in/mntes/", ""),
];

/// What people call a folder, what Windows calls it, and what to show.
const FOLDERS: &[(&[&str], &str, &str)] = &[
    (&["downloads", "download"], "shell:Downloads", "Downloads"),
    (&["documents", "my documents"], "shell:Personal", "Documents"),
    (&["pictures", "my pictures"], "shell:My Pictures", "Pictures"),
    (&["music", "my music"], "shell:My Music", "Music"),
    (&["videos", "my videos"], "shell:My Video", "Videos"),
    (&["desktop"], "shell:Desktop", "Desktop"),
    (&["recycle bin", "trash", "bin"], "shell:RecycleBinFolder", "Recycle Bin"),
    (&["this pc", "my computer", "my pc"], "shell:MyComputerFolder", "This PC"),
];

const PAGES: &[(&[&str], &str)] = &[
    (&["wifi", "wi-fi", "wi fi", "wireless"], "network-wifi"),
    (&["network", "internet", "ethernet"], "network-status"),
    (&["bluetooth"], "bluetooth"),
    (&["display", "screen", "brightness", "resolution"], "display"),
    (&["night light"], "nightlight"),
    (&["sound", "audio", "volume", "speaker", "microphone"], "sound"),
    (&["battery", "power", "sleep"], "powersleep"),
    (&["notification", "notifications"], "notifications"),
    (&["storage"], "storagesense"),
    (&["apps", "installed apps", "programs"], "appsfeatures"),
    (&["default apps", "default browser"], "defaultapps"),
    (&["startup", "startup apps"], "startupapps"),
    (&["background", "wallpaper"], "personalization-background"),
    (&["theme", "themes"], "themes"),
    (&["colour", "colours", "color", "colors", "dark mode"], "colors"),
    (&["lock screen"], "lockscreen"),
    (&["taskbar"], "taskbar"),
    (&["mouse"], "mousetouchpad"),
    (&["touchpad"], "devices-touchpad"),
    (&["keyboard"], "typing"),
    (&["printer", "printers"], "printers"),
    (&["date", "time", "date and time", "clock"], "dateandtime"),
    (&["language", "region"], "regionlanguage"),
    (&["accessibility"], "easeofaccess"),
    (&["privacy"], "privacy"),
    (&["vpn"], "network-vpn"),
    (&["hotspot", "mobile hotspot"], "network-mobilehotspot"),
    (&["windows update", "update", "updates"], "windowsupdate"),
    (&["about", "system", "pc"], "about"),
];

/// Endings that belong to files rather than websites.
const FILES: &[&str] = &[
    "txt", "pdf", "doc", "docx", "xls", "xlsx", "csv", "ppt", "pptx", "png", "jpg", "jpeg", "gif", "webp", "svg", "mp3", "mp4", "wav", "mkv", "zip", "rar",
    "7z", "exe", "msi", "bat", "cmd", "ps1", "py", "js", "ts", "json", "toml", "yaml", "yml", "html", "css", "md", "rs", "c", "cpp", "h", "java", "log", "ini", "dll", "lnk",
];

const GO: &[&str] = &[
    "go to", "goto", "go on", "navigate to", "browse to", "browse", "visit", "head to", "take me to", "bring up", "pull up", "open up", "open", "launch", "start", "load", "show me", "show",
];
/// Verbs that can only mean a place, so an unknown name after them is still not a control to guess at.
pub const TRAVEL: &[&str] = &["go to", "goto", "navigate to", "browse to", "browse", "visit", "take me to", "open", "launch", "start", "load", "show me", "bring up", "pull up", "open up"];
const SEEK: &[&str] = &["search for", "search", "look up", "look for", "find me", "find", "google"];

fn find(name: &str) -> Option<&'static Site> {
    let name = name.trim();
    SITES.iter().find(|s| s.names.iter().any(|n| n.eq_ignore_ascii_case(name)))
}

/// What the table of everyday words needs to know about places.
pub fn site_name(said: &str) -> Option<&'static str> {
    let said = without_browser(lead(said, &["the", "my"]).filter(|(_, r)| !r.is_empty()).map_or(said, |(_, r)| r));
    find(said).filter(|_| !ordinary(said) && !said.eq_ignore_ascii_case("maps")).map(|s| s.names[0])
}
pub fn site_names() -> impl Iterator<Item = &'static str> {
    SITES.iter().map(|s| s.names[0])
}
pub fn folder_name(said: &str) -> Option<&'static str> {
    let name = tail(said, &["folder"]).map_or(said, |(r, _)| r);
    FOLDERS.iter().find(|f| f.0.iter().any(|n| n.eq_ignore_ascii_case(name))).map(|f| f.2)
}
/// "Raised their prices again" says something about a site and is nothing to look for there.
pub fn chatter(s: &str) -> bool {
    words(s).iter().any(|w| ["is", "was", "are", "were", "has", "had", "their", "its", "again", "keeps", "raised", "went", "got", "annoying", "sucks", "should", "would", "isn", "doesn", "won"].contains(&w.as_str()))
}
/// Folders everyone has, by the word that is said for them.
pub const FOLDER_WORDS: &[&str] = &["downloads", "documents", "pictures", "music", "videos", "desktop"];
pub fn page_name(said: &str) -> Option<&'static str> {
    PAGES.iter().find(|p| p.0.iter().any(|n| n.eq_ignore_ascii_case(said.trim()))).map(|p| p.0[0])
}
pub fn is_file_ending(end: &str) -> bool {
    FILES.contains(&end)
}

/// Names that on their own are just as likely to be something on screen.
fn ordinary(name: &str) -> bool {
    ["images", "map"].iter().any(|n| name.eq_ignore_ascii_case(n))
}

fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len() * 2);
    for b in text.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out += &format!("%{b:02X}"),
        }
    }
    out
}

fn step(raw: String, shown: String, address: String) -> Option<Step> {
    safe_address(&address).then(|| Step { target: shown, text: address, ..Step::new(Kind::Web, &raw) })
}

fn searching(s: &Site, query: &str) -> Option<Step> {
    let query = unquote(query).trim().replace(['"', '\u{201C}', '\u{201D}', '\n', '\r'], " ");
    let query: String = query.trim().chars().take(400).collect();
    if words(&query).is_empty() {
        return None;
    }
    let name = s.names[0];
    step(format!("search {name} for \"{query}\""), format!("search {name} for \"{}\"", tame(&query, 80)), format!("{}{}", s.search?, encode(&query)))
}

/// A search with Google, for words that mean nothing on this screen.
pub fn google(query: &str) -> Option<Step> {
    searching(&SITES[0], query)
}

fn home(s: &Site) -> Option<Step> {
    // An installed app of the same name comes first; Google and YouTube are the same thing either way.
    let app = s.names[0].to_string();
    step(format!("go to \"{}\"", s.home), format!("open {} in your browser", s.names[0]), s.home.into()).map(|v| Step { other: app, ..v })
}

/// "example.com/page" or a full address.
fn address(s: &str) -> Option<Step> {
    let s = unquote(s).trim();
    let full = lead(s, &["https", "http"]).is_some() && s.contains("://");
    if s.contains(char::is_whitespace) || !s.is_ascii() {
        return None;
    }
    if !full {
        let host = s.split(['/', '?', '#']).next()?;
        let (name, ending) = host.rsplit_once('.')?;
        let port = ending.contains(':');
        if name.is_empty() || port || ending.len() < 2 || !ending.bytes().all(|b| b.is_ascii_alphabetic()) || FILES.contains(&ending.to_ascii_lowercase().as_str()) {
            return None;
        }
    }
    let to = if full { s.to_string() } else { format!("https://{s}") };
    let host = to.split("://").nth(1)?.split(['/', '?', '#']).next()?.to_ascii_lowercase();
    step(format!("go to \"{to}\""), format!("open {} in your browser", tame(&host, 60)), to)
}

fn folder(s: &str) -> Option<Step> {
    let name = tail(s, &["folder"]).map_or(s, |(r, _)| r);
    let (_, to, shown) = FOLDERS.iter().find(|f| f.0.iter().any(|n| n.eq_ignore_ascii_case(name)))?;
    step(format!("open the {shown} folder"), format!("open the {shown} folder"), to.to_string())
}

fn page(s: &str) -> Option<Step> {
    let (name, said) = match tail(s, &["settings page", "settings", "setting", "options"]) {
        Some((n, _)) => (lead(n, &["windows"]).filter(|(_, r)| !r.is_empty() && !r.eq_ignore_ascii_case("update")).map_or(n, |(_, r)| r), true),
        None => (s, false),
    };
    if said && name.eq_ignore_ascii_case("windows") {
        return step("open windows settings".into(), "open Windows settings".into(), "ms-settings:".into());
    }
    if !said && !name.eq_ignore_ascii_case("windows update") {
        return None;
    }
    let (names, to) = PAGES.iter().find(|p| p.0.iter().any(|n| n.eq_ignore_ascii_case(name)))?;
    let shown = names[0];
    step(format!("open {shown} settings"), format!("open the {shown} settings"), format!("ms-settings:{to}"))
}

/// The sites that `s` can start with, and what follows. The longest name comes first, so "google maps" is not Google, but
/// "google search red shoes" can still be read as Google and "search red shoes".
fn site_first(s: &str) -> Vec<(&'static Site, &str)> {
    let mut hits: Vec<_> = SITES.iter().flat_map(|site| site.names.iter().filter_map(move |n| lead(s, std::slice::from_ref(n)).map(|(_, r)| (n.len(), site, r)))).collect();
    hits.sort_by_key(|h| std::cmp::Reverse(h.0));
    hits.into_iter().map(|(_, site, r)| (site, r)).collect()
}

/// The same at the end, after "on" and the like.
fn site_last(s: &str) -> Option<(&str, &'static Site)> {
    let hits = SITES.iter().flat_map(|site| site.names.iter().filter_map(move |n| tail(s, std::slice::from_ref(n)).map(|(r, _)| (n.len(), site, r))));
    let (_, site, rest) = hits.max_by_key(|h| h.0)?;
    let rest = tail(rest, &["the"]).map_or(rest, |(r, _)| r);
    let (rest, _) = tail(rest, &["on", "in", "using", "with", "from", "at", "via"])?;
    (!rest.is_empty()).then_some((rest, site))
}

/// Whether it ends with where to look: "search for shoes on Google".
pub fn names_place(s: &str) -> bool {
    site_last(s).is_some()
}

/// A search on a site that offers none becomes a Google search that names it.
fn on(site: &Site, query: &str) -> Option<Step> {
    if site.search.is_some() { searching(site, query) } else { google(&format!("{} on {}", unquote(query), site.names[0])) }
}

/// The browser the person named for it: "open gmail in chrome".
pub fn browser(said: &str) -> &'static str {
    let said = words(said);
    let named = |n: &str| ["in", "on", "using", "with"].iter().any(|at| crate::words::has_run(&said, &words(&format!("{at} {n}"))));
    [("google chrome", "chrome"), ("chrome", "chrome"), ("microsoft edge", "msedge"), ("edge", "msedge"), ("firefox", "firefox"), ("brave", "brave")].iter().find(|b| named(b.0)).map_or("", |b| b.1)
}

/// The well-known websites that a request names, also when one is a letter off: "gamil".
pub fn named(said: &str) -> Vec<&'static str> {
    let said = words(said);
    let near = |n: &str| n.len() >= 5 && said.iter().any(|w| w.len().abs_diff(n.len()) <= 1 && w.chars().next() == n.chars().next() && crate::words::ratio(w, n) >= 0.8);
    SITES.iter().map(|s| s.names[0]).filter(|n| !ordinary(n)).filter(|n| { let low = n.to_lowercase(); crate::words::has_run(&said, &words(&low)) || !low.contains(' ') && near(&low) }).collect()
}

pub const DRAFT: &str = "https://mail.google.com/mail/?view=cm";
/// A mail that is written but not sent: Gmail opens it filled in.
pub fn draft(to: &str, title: &str, text: &str) -> Option<Step> {
    let fine = |c: char| c.is_ascii_alphanumeric() || ".@_+-".contains(c);
    if to.matches('@').count() != 1 || !to.chars().all(fine) {
        return None;
    }
    let (title, text): (String, String) = (title.chars().take(150).collect(), text.chars().take(1000).collect());
    let shown = format!("open a draft to {to} in Gmail, \"{}\": \"{}\"", tame(&title, 80).replace('"', "'"), tame(&text, 300).replace('"', "'"));
    step(shown.clone(), shown, format!("{DRAFT}&fs=1&to={}&su={}&body={}", encode(to), encode(&title), encode(&text)))
}

fn without_browser(s: &str) -> &str {
    let ends = [
        "in my browser", "in the browser", "in a browser", "in browser", "in a new tab", "in new tab", "in google chrome", "in chrome", "in edge", "in microsoft edge", "in firefox", "in brave",
        "website", "web site", "site", "homepage", "home page",
    ];
    let mut s = s;
    while let Some((r, _)) = tail(s, &ends).filter(|(r, _)| !r.is_empty()) {
        s = r;
    }
    s
}

/// Turns a request about a place into a step. `None` when it is about something else.
pub fn parse(s: &str) -> Option<Step> {
    let s = s.trim();
    let bare = without_browser(s);
    if let Some(found) = find(bare) {
        // Named alone. Words that are also ordinary button names do not count.
        return if ordinary(bare) || bare.eq_ignore_ascii_case("maps") { None } else { home(found) };
    }
    if let Some((_, rest)) = lead(s, &["directions to", "directions from", "get directions to", "show me the way to", "show directions to", "navigate me to"]).filter(|(_, r)| !r.is_empty()) {
        return searching(&SITES[2], &format!("directions to {rest}"));
    }
    // "Look up on YouTube how to lock a bike"
    if let Some((_, rest)) = lead(s, &["look up", "search", "find", "look"]).and_then(|(_, r)| lead(r, &["on", "in"])) {
        for (site, query) in site_first(rest) {
            let query = lead(query, &["for"]).map_or(query, |(_, r)| r);
            if !query.is_empty() && !ordinary(site.names[0]) {
                return on(site, query);
            }
        }
    }
    if let Some((_, rest)) = lead(s, &["search the web for", "search the internet for", "search online for", "search the web", "search the internet", "search online", "web search for", "web search", "do a web search for", "do a google search for", "google search for", "google for", "look up"]) {
        return match site_last(rest) {
            Some((query, site)) => on(site, query),
            None => google(tail(rest, &["online", "on the web", "on the internet"]).map_or(rest, |(r, _)| r)),
        };
    }
    if let Some((verb, rest)) = lead(s, &["search", "look for", "find me", "find", "play", "watch", "listen to", "google", "show me", "show"]).filter(|(_, r)| !r.is_empty()) {
        // "google can you search on google for cats": the request was put behind the word once more.
        if verb == "google" {
            let again = crate::sense::tidy(rest);
            if let Some(found) = lead(&again, &["search", "google"]).and_then(|_| parse(&again)) {
                return Some(found);
            }
        }
        // "search YouTube for cats", "search on google for cats", "search on google cats"
        let on_it = lead(rest, &["on", "in"]).map(|(_, r)| r);
        let place = on_it.unwrap_or(rest);
        let place = lead(place, &["the"]).map_or(place, |(_, r)| r);
        for (site, query) in site_first(place).into_iter().filter(|_| verb == "search") {
            if let Some((_, query)) = lead(query, &["for"]).filter(|(_, q)| !q.is_empty()) {
                return on(site, query);
            }
            if on_it.is_some() && !query.is_empty() && !ordinary(site.names[0]) {
                return on(site, query);
            }
        }
        let query = lead(rest, &["for"]).map_or(rest, |(_, r)| r);
        if let Some((query, site)) = site_last(query) {
            return on(site, query);
        }
        if let Some((query, _)) = tail(query, &["online", "on the web", "on the internet"]).filter(|(q, _)| !q.is_empty()) {
            return google(query);
        }
        if verb == "google" {
            return google(query);
        }
    }
    let (verb, rest) = lead(s, GO).filter(|(_, r)| !r.is_empty())?;
    let whole = lead(rest, &["the", "my"]).filter(|(_, r)| !r.is_empty()).map_or(rest, |(_, r)| r);
    let name = without_browser(whole);
    if let Some(v) = address(name).or_else(|| find(name).filter(|_| !ordinary(name)).and_then(home)).or_else(|| page(name)).or_else(|| folder(name)) {
        return Some(v);
    }
    // "go to google and search for cats" said without a pause, or "open youtube to find cats".
    for (site, more) in site_first(name) {
        let more = lead(more, &["and then", "and", "to", "then"]).map_or(more, |(_, r)| r);
        if let Some((_, query)) = lead(more, SEEK).or_else(|| lead(more, &["for"])).filter(|(_, q)| !q.is_empty()) {
            return on(site, lead(query, &["for"]).map_or(query, |(_, r)| r));
        }
    }
    // "go to the passport website": there is such a thing, but only a search engine knows where.
    let site = tail(whole, &["website", "web site", "homepage"]).is_some();
    (site && verb != "show").then(|| google(whole)).flatten()
}

/// Puts "go to google" and "search for cats" together: searching is one step, not a page, a box and the Enter key.
pub fn join(parts: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(parts.len());
    let mut parts = parts.into_iter().peekable();
    while let Some(part) = parts.next() {
        let said = crate::steps::polite(&part);
        let site = lead(said, GO).and_then(|(_, r)| find(without_browser(lead(r, &["the"]).map_or(r, |(_, r)| r))));
        let next = parts.peek().map(|n| crate::steps::polite(n));
        if let (Some(site), Some(next)) = (site, next) {
            let typed = lead(next, &["type in", "type", "write", "enter"]).map(|(_, r)| r).filter(|r| !r.is_empty() && !r.eq_ignore_ascii_case("key"));
            // A search that names its own place stays as it is.
            let own = parse(next).is_some() && !next.to_lowercase().starts_with("look up");
            let sought = lead(next, SEEK).map(|(_, r)| lead(r, &["for"]).map_or(r, |(_, r)| r)).filter(|r| !r.is_empty());
            if own && sought.and_then(site_last).is_some_and(|(_, s)| s.search.is_some()) {
                continue; // the search opens its own site, so this one would only be in the way
            }
            if let Some(joined) = sought.or(typed).and_then(|q| on(site, q)) {
                out.push(joined.raw);
                parts.next();
                // The words were typed, so Enter only sends them.
                if parts.peek().is_some_and(|p| ["press enter", "hit enter", "press the enter key", "press enter key", "search", "click search", "click on search", "press search"].iter().any(|e| crate::steps::polite(p).eq_ignore_ascii_case(e))) {
                    parts.next();
                }
                continue;
            }
        }
        out.push(part);
    }
    out
}

/// A search on the web, not only an address.
pub fn is_search(step: &Step) -> bool {
    step.kind == Kind::Web && step.raw.starts_with("search ")
}

/// The front page of a site that everybody knows, with nothing added to it.
pub fn is_home(address: &str) -> bool {
    let bare = |a: &str| a.trim_start_matches("https://").trim_start_matches("www.").trim_end_matches('/').to_ascii_lowercase();
    SITES.iter().any(|s| bare(s.home) == bare(address))
}

/// "Search for cats" while a browser is in front: on the site that is open, if it is one with a search of its own.
pub fn here(title: &str, query: &str) -> Option<Step> {
    let parts: Vec<&str> = title.split(['-', '\u{2013}', '\u{2014}', '|']).map(str::trim).collect();
    // The last part is the browser's own name.
    let sites = parts.iter().rev().skip(usize::from(parts.len() > 1)).find_map(|p| find(p).filter(|s| s.search.is_some()));
    match sites {
        Some(site) => searching(site, query),
        None if parts.iter().any(|p| ["new tab", "new page", "start page", "blank page", "untitled"].contains(&p.to_lowercase().as_str())) => google(query),
        None => None,
    }
}

/// What the person wants found, without the words that only say "go there".
pub fn gist(s: &str) -> &str {
    let s = crate::steps::polite(s);
    let s = lead(s, TRAVEL).or_else(|| lead(s, SEEK)).filter(|(_, r)| !r.is_empty()).map_or(s, |(_, r)| r);
    lead(s, &["for", "the"]).filter(|(_, r)| !r.is_empty()).map_or(s, |(_, r)| r)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::steps::{parse as whole, split};

    #[test]
    fn many_ways_to_say_it() {
        const G: &str = "https://www.google.com/search?q=";
        for (said, want) in [
            ("go to google and search the live status for train 12533 on NTES", format!("{G}the%20live%20status%20for%20train%2012533%20on%20NTES")),
            ("Go to Google, and search the live status for train 12533 on NTES.", format!("{G}the%20live%20status%20for%20train%2012533%20on%20NTES")),
            ("please go to google.com then search for red shoes", format!("{G}red%20shoes")),
            ("go to google search red shoes", format!("{G}red%20shoes")),
            ("open google and type red shoes and press enter", format!("{G}red%20shoes")),
            ("google red shoes", format!("{G}red%20shoes")),
            ("search google for red shoes", format!("{G}red%20shoes")),
            ("search for red shoes on google", format!("{G}red%20shoes")),
            ("search the web for \"a, then b\"", format!("{G}a%2C%20then%20b")),
            ("look up C++ & Rust", format!("{G}C%2B%2B%20%26%20Rust")),
            ("search train 12533 on NTES", format!("{G}train%2012533%20on%20NTES")),
            ("go to the passport seva website", format!("{G}passport%20seva%20website")),
            ("open youtube and search for lo-fi", "https://www.youtube.com/results?search_query=lo-fi".into()),
            ("go to google and search cats on youtube", "https://www.youtube.com/results?search_query=cats".into()),
            ("play kesariya on youtube", "https://www.youtube.com/results?search_query=kesariya".into()),
            ("directions to Howrah station", "https://www.google.com/maps/search/?api=1&query=directions%20to%20Howrah%20station".into()),
            ("search for \u{926}\u{93f}\u{932} on google", format!("{G}%E0%A4%A6%E0%A4%BF%E0%A4%B2")),
            ("go to google", "https://www.google.com/".into()),
            ("open google maps", "https://www.google.com/maps".into()),
            ("go to NTES", "https://enquiry.indianrail.gov.in/mntes/".into()),
            ("open youtube in chrome", "https://www.youtube.com/".into()),
            ("visit example.com/a?b=c", "https://example.com/a?b=c".into()),
            ("go to https://news.ycombinator.com", "https://news.ycombinator.com".into()),
            ("open my downloads folder", "shell:Downloads".into()),
            ("open downloads", "shell:Downloads".into()),
            ("open the recycle bin", "shell:RecycleBinFolder".into()),
            ("open bluetooth settings", "ms-settings:bluetooth".into()),
            ("go to windows wifi settings", "ms-settings:network-wifi".into()),
            ("check nothing; open windows update", "ms-settings:windowsupdate".into()),
        ] {
            let steps = join(split(said));
            let last = whole(steps.last().unwrap());
            assert_eq!((last.kind, last.text.as_str()), (Kind::Web, want.as_str()), "{said}: {steps:?}");
            assert!(steps.len() == 1 || said.contains(';'), "{said}: {steps:?}");
            // Saved in a routine, it means the same again.
            let again = whole(&last.raw);
            assert_eq!((again.kind, &again.text, split(&last.raw).len()), (Kind::Web, &last.text, 1), "{}", last.raw);
        }
    }

    #[test]
    fn leaves_other_requests_alone() {
        for said in [
            "open notepad", "open report.pdf", "open the File menu", "click Google", "search for red shoes", "show desktop icons", "go to line 5", "open settings", "find next", "show details",
            "type google in Name", "go back", "open a new tab", "images", "find on the page", "start the timer", "open notes.txt", "show images", "play", "open file:///c:/x", "go to javascript:alert(1)",
            "open \\\\server\\share", "go to https://a@b.com/", "click Search on Google",
        ] {
            assert!(whole(said).kind != Kind::Web, "{said}: {:?}", whole(said));
        }
        assert_eq!(join(split("open notepad and type hello")), ["open notepad", "type hello"]);
        assert_eq!(join(split("go to google and click Images")), ["go to google", "click Images"]);
    }

    #[test]
    fn searches_where_you_are() {
        let to = |title: &str| here(title, "cats").map(|s| s.text);
        assert_eq!(to("dogs - YouTube - Google Chrome").unwrap(), "https://www.youtube.com/results?search_query=cats");
        assert_eq!(to("New Tab - Google Chrome").unwrap(), "https://www.google.com/search?q=cats");
        assert_eq!(to("My bank - Google Chrome"), None);
    }
}
