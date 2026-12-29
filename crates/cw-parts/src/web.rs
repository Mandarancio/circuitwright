//! The web, as far as a design needs it: a search, and pages and data sheets
//! by their address. A language model may ask for both, so nothing here
//! reaches into the user's own network.

use std::io::Read;
use std::net::{IpAddr, ToSocketAddrs};
use std::time::Duration;

use url::Url;

const SEARCH: &str = "https://html.duckduckgo.com/html/";
/// The most that is fetched, in bytes.
const MOST: u64 = 50 << 20;
/// How often a server may send on to another address.
const HOPS: usize = 6;
/// The longest that is searched for, in bytes.
const WORDS: usize = 200;

/// What a search found.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub title: String,
    pub address: String,
    pub about: String,
}

/// What was at an address.
#[derive(Debug, Clone)]
pub struct Fetched {
    /// Where it was in the end.
    pub address: Url,
    pub bytes: Vec<u8>,
}

impl Fetched {
    pub fn is_pdf(&self) -> bool {
        // Some have a few bytes before it.
        self.bytes.windows(5).take(1024).any(|five| five == b"%PDF-")
    }
}

/// Which computers may be asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    /// Only those on the internet, not this one or its neighbours.
    Internet,
    /// Any, for tests.
    Anywhere,
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(60)))
        .user_agent("Mozilla/5.0 (compatible; circuit-tool/0.1)")
        // Each address is looked at before it is asked.
        .max_redirects(0)
        .max_redirects_will_error(false)
        .http_status_as_error(false)
        .build()
        .into()
}

fn on_the_internet(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let [a, b, ..] = ip.octets();
            let shared = a == 100 && (64..128).contains(&b);
            !(ip.is_private() || ip.is_loopback() || ip.is_link_local() || ip.is_unspecified())
                && !(ip.is_broadcast() || ip.is_multicast() || a == 0 || a >= 240 || shared)
        }
        IpAddr::V6(ip) => match ip.to_ipv4_mapped() {
            Some(ip) => on_the_internet(ip.into()),
            None => {
                let first = ip.segments()[0];
                !(ip.is_loopback() || ip.is_unspecified() || ip.is_multicast())
                    && first & 0xfe00 != 0xfc00
                    && first & 0xffc0 != 0xfe80
            }
        },
    }
}

/// Whether an address may be asked, or why not.
fn may_ask(address: &Url, reach: Reach) -> Result<(), String> {
    if !["http", "https"].contains(&address.scheme()) {
        return Err(format!("{address} is no address of the web"));
    }
    if !address.username().is_empty() || address.password().is_some() {
        return Err("an address with a name or a password in it is not asked".into());
    }
    if reach == Reach::Anywhere {
        return Ok(());
    }
    let host = address.host_str().ok_or("the address names no server")?;
    let port = address.port_or_known_default().unwrap_or(443);
    let bare = host.trim_matches(['[', ']']);
    let found = (bare, port).to_socket_addrs().map_err(|_| format!("there is no server {host}"))?;
    match found.into_iter().all(|at| on_the_internet(at.ip())) {
        true => Ok(()),
        false => Err(format!("{host} is in the local network, where nothing is fetched from")),
    }
}

/// Fetches what is at an address. Takes seconds; not for the window's thread.
pub fn fetch(address: &str, reach: Reach) -> Result<Fetched, String> {
    let mut address =
        Url::parse(address.trim()).map_err(|_| format!("`{}` is no address", address.trim()))?;
    for _ in 0..HOPS {
        may_ask(&address, reach)?;
        let host = address.host_str().unwrap_or_default().to_string();
        let answer = agent().get(address.as_str()).call();
        let mut answer = answer.map_err(|error| format!("{host} cannot be reached: {error}"))?;
        let status = answer.status().as_u16();
        if (300..400).contains(&status) {
            let to = answer.headers().get("location").and_then(|to| to.to_str().ok());
            address = to.and_then(|to| address.join(to).ok()).ok_or("the server sends on to nowhere")?;
            continue;
        }
        match status {
            200..300 => {}
            404 | 410 => return Err("there is nothing at that address".into()),
            _ => return Err(format!("{host} refuses, with code {status}")),
        }
        let mut bytes = Vec::new();
        let reader = answer.body_mut().as_reader();
        reader.take(MOST + 1).read_to_end(&mut bytes).map_err(|error| format!("the download broke off: {error}"))?;
        if bytes.len() as u64 > MOST {
            return Err("the file is too large".into());
        }
        return Ok(Fetched { address, bytes });
    }
    Err("the server sends on from one address to the next".into())
}

/// Searches the web, by DuckDuckGo.
pub fn search(words: &str) -> Result<Vec<Found>, String> {
    let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
    if words.is_empty() || words.len() > WORDS {
        return Err(format!("a search has between 1 and {WORDS} letters"));
    }
    let mut address = Url::parse(SEARCH).expect("a good address");
    address.query_pairs_mut().append_pair("q", &words);
    let page = fetch(address.as_str(), Reach::Internet)?;
    let page = String::from_utf8_lossy(&page.bytes);
    let found = results(&page);
    match found.is_empty() && !page.contains("no-results") {
        true => Err("the search engine gives no answer now: try again later, or give the address".into()),
        false => Ok(found),
    }
}

/// The value of an attribute in the text of a tag.
fn attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let rest = &tag[tag.find(&format!("{name}=\""))? + name.len() + 2..];
    rest.split('"').next()
}

fn results(page: &str) -> Vec<Found> {
    let mut found: Vec<Found> = Vec::new();
    for piece in page.split("<a ").skip(1) {
        let Some((tag, rest)) = piece.split_once('>') else { continue };
        let text = || text_of(rest.split("</a>").next().unwrap_or_default()).replace('\n', " ");
        match attribute(tag, "class") {
            Some("result__a") => {
                let to = attribute(tag, "href").map(entities).unwrap_or_default();
                let base = Url::parse(SEARCH).expect("a good address");
                let Ok(to) = base.join(&to) else { continue };
                // The address itself is in the one that counts the click.
                let real = to.query_pairs().find(|pair| pair.0 == "uddg").map(|pair| pair.1.into_owned());
                let address = real.unwrap_or_else(|| to.to_string());
                // The others are advertisements.
                if !address.contains("duckduckgo.com/") {
                    found.push(Found { title: text(), address, about: String::new() });
                }
            }
            Some("result__snippet") => {
                let to = attribute(tag, "href").map(entities).unwrap_or_default();
                if let Some(last) = found.last_mut()
                    && !to.contains("/y.js")
                {
                    last.about = text();
                }
            }
            _ => {}
        }
    }
    found.truncate(8);
    found
}

fn entities(text: &str) -> String {
    let mut plain = String::new();
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        plain += &rest[..at];
        rest = &rest[at..];
        let end = rest.char_indices().take(10).find(|(_, c)| *c == ';').map(|(end, _)| end);
        let known = end.and_then(|end| {
            let name = &rest[1..end];
            let number = name.strip_prefix('#').and_then(|number| match number.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok(),
                None => number.parse().ok(),
            });
            let sign = match name {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "nbsp" => Some(' '),
                "micro" => Some('µ'),
                "ohm" | "Omega" => Some('Ω'),
                "deg" => Some('°'),
                "plusmn" => Some('±'),
                _ => number.and_then(char::from_u32),
            };
            Some((sign?, end))
        });
        match known {
            Some((sign, end)) => {
                plain.push(sign);
                rest = &rest[end + 1..];
            }
            None => {
                plain.push('&');
                rest = &rest[1..];
            }
        }
    }
    plain + rest
}

/// The text of a page, without its tags, scripts and empty lines.
pub fn text_of(html: &str) -> String {
    // Only the letters of ASCII change, so places stay as they are.
    let small = html.to_ascii_lowercase();
    let mut text = String::new();
    let mut at = 0;
    while let Some(start) = small[at..].find('<').map(|start| start + at) {
        text += &html[at..start];
        let hidden = ["script", "style", "svg", "noscript"]
            .iter()
            .find(|name| small[start + 1..].starts_with(**name));
        let end = match hidden {
            Some(name) => small[start..].find(&format!("</{name}")).map(|end| end + start + 2),
            None if small[start..].starts_with("<!--") => small[start..].find("-->").map(|end| end + start),
            None => Some(start),
        };
        let Some(end) = end.and_then(|end| small[end..].find('>').map(|close| close + end + 1)) else {
            at = html.len();
            break;
        };
        let name = small[start + 1..end].trim_start_matches('/');
        let name = name.split(|c: char| !c.is_ascii_alphanumeric()).next().unwrap_or_default();
        let blocks = ["p", "br", "div", "li", "tr", "h1", "h2", "h3", "h4", "h5", "table", "section", "ul"];
        text.push_str(match name {
            _ if blocks.contains(&name) => "\n",
            "td" | "th" => " ",
            _ => "",
        });
        at = end;
    }
    text += &html[at..];
    let lines = entities(&text);
    let lines = lines.lines().map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "));
    lines.filter(|line| !line.is_empty()).collect::<Vec<_>>().join("\n")
}

/// The PDFs that a page links to.
pub fn pdfs(page: &Fetched) -> Vec<String> {
    let html = String::from_utf8_lossy(&page.bytes);
    let mut found: Vec<String> = Vec::new();
    for name in ["href=\"", "src=\"", "content=\""] {
        for rest in html.split(name).skip(1) {
            let to = entities(rest.split('"').next().unwrap_or_default());
            let Ok(to) = page.address.join(&to) else { continue };
            let pdf = to.path().to_ascii_lowercase().ends_with(".pdf");
            if pdf && to != page.address && !found.iter().any(|known| known == to.as_str()) {
                found.push(to.to_string());
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_users_own_network_is_not_reached() {
        for ip in ["127.0.0.1", "10.0.0.1", "192.168.1.1", "172.16.0.1", "169.254.169.254", "100.64.0.1", "0.0.0.0", "::1", "fd00::1", "fe80::1", "::ffff:127.0.0.1"] {
            assert!(!on_the_internet(ip.parse().unwrap()), "{ip}");
        }
        assert!(on_the_internet("8.8.8.8".parse().unwrap()) && on_the_internet("2606:4700::1".parse().unwrap()));
        for address in ["http://127.0.0.1:1/x.pdf", "http://[::1]/", "http://localhost/", "file:///etc/passwd", "ftp://a.b/c", "http://me:secret@example.com/"] {
            assert!(fetch(address, Reach::Internet).is_err(), "{address}");
        }
    }

    #[test]
    fn what_a_search_found() {
        let page = r#"<a rel="nofollow" class="result__a" href="//duckduckgo.com/y.js?ad_domain=x">Ad</a>
            <a class="result__snippet" href="//duckduckgo.com/y.js?ad">Buy</a>
            <h2><a rel="nofollow" class="result__a" href="//duckduckgo.com/l/?uddg=https%3A%2F%2Fa.com%2FNE%2D555.pdf&amp;rut=1">The <b>NE555</b> &amp; more</a></h2>
            <a class="result__snippet" href="//duckduckgo.com/l/?uddg=https%3A%2F%2Fa.com">A <b>timer</b></a>"#;
        assert_eq!(
            results(page),
            [Found { title: "The NE555 & more".into(), address: "https://a.com/NE-555.pdf".into(), about: "A timer".into() }]
        );
    }

    #[test]
    fn a_page_as_text() {
        let page = "<html><head><style>a{}</style><script>if (a<b) {}</script></head><!-- no --><p>4.7&nbsp;k&#937;</p><td>1</td><td>2</td> a & b<br>é";
        assert_eq!(text_of(page), "4.7 kΩ\n1 2 a & b\né");
        assert_eq!(text_of("a <script> never closed"), "a");
    }

    #[test]
    fn the_pdfs_of_a_page() {
        let html = r#"<a href="/ds/x.pdf?a=1&amp;b=2">x</a><a href="y.html">y</a><iframe src="https://b.com/Z.PDF"></iframe>"#;
        let page = Fetched { address: Url::parse("https://a.com/p/q").unwrap(), bytes: html.into() };
        assert_eq!(pdfs(&page), ["https://a.com/ds/x.pdf?a=1&b=2", "https://b.com/Z.PDF"]);
    }
}
