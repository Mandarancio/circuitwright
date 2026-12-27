//! Parts on sale, by the search of the JLCPCB and LCSC catalogue, and files
//! of parts by their address.
//!
//! The search gives facts: the maker's number, the package, the price. The
//! symbol and the footprint are then those of the libraries here that fit,
//! by [`draft_of`]. The drawings of EasyEDA are in [`crate::easyeda`], for
//! those who accept their licence.

use std::io::Read;
use std::time::Duration;

use serde::Deserialize;

use crate::catalogue::{Catalogue, Entry, Filter, Sort};
use crate::draft::{Draft, FAMILIES, as_name};

const SEARCH: &str = "https://jlcsearch.tscircuit.com/api/search";
const DETAIL: &str = "https://wmsc.lcsc.com/ftps/wm/product/detail";
/// The most a downloaded file may hold.
const MOST: u64 = 50 << 20;

/// A part on sale.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct Offer {
    /// The number of LCSC, without its `C`.
    pub lcsc: u64,
    /// The maker's number.
    #[serde(rename = "mfr", default)]
    pub name: String,
    #[serde(default)]
    pub package: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub stock: u64,
    #[serde(default)]
    pub price: Option<f64>,
    /// Whether JLCPCB places it without an extra fee.
    #[serde(default)]
    pub is_basic: bool,
}

impl Offer {
    pub fn page(&self) -> String {
        format!("https://www.lcsc.com/product-detail/C{}.html", self.lcsc)
    }
}

pub(crate) fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(30)))
        .user_agent("circuit-tool/0.1")
        .build()
        .into()
}

pub(crate) fn failed(error: ureq::Error) -> String {
    match error {
        ureq::Error::StatusCode(404) => "There is nothing at that address".into(),
        ureq::Error::StatusCode(code) => format!("The server refused, with code {code}"),
        error => format!("The server cannot be reached: {error}"),
    }
}

/// Searches the parts on sale. Takes a second; not for the window's thread.
pub fn search(text: &str) -> Result<Vec<Offer>, String> {
    let call = agent().get(SEARCH).query("q", text).query("limit", "40").query("full", "true").call();
    let text = call.map_err(failed)?.body_mut().read_to_string().map_err(failed)?;
    offers(&text)
}

fn offers(text: &str) -> Result<Vec<Offer>, String> {
    #[derive(Deserialize)]
    struct Answer {
        components: Vec<Offer>,
    }
    let answer: Answer =
        serde_json::from_str(text).map_err(|error| format!("The answer cannot be read: {error}"))?;
    let mut offers = answer.components;
    for offer in &mut offers {
        offer.description = plain(&offer.description);
        offer.package = plain(&offer.package);
    }
    Ok(offers)
}

/// The words the shop leaves in Chinese, in English; a longer one first.
const WORDS: [(&str, &str); 16] = [
    ("弯插", "THT, right angle"),
    ("卧贴", "horizontal"),
    ("立贴", "vertical"),
    ("插件", "THT"),
    ("贴片", "SMD"),
    ("直插", "THT"),
    ("直脚", "straight pins"),
    ("可编程充电电流", "programmable charge current"),
    ("欠压锁定", "undervoltage lockout"),
    ("过压保护", "overvoltage protection"),
    ("恒流充电", "constant current charging"),
    ("恒压充电", "constant voltage charging"),
    ("涓流充电", "trickle charging"),
    ("自动再充电", "automatic recharge"),
    ("充电终止", "charge termination"),
    ("软启动", "soft start"),
];

/// A text without the words and signs of Chinese that the shop leaves in it.
fn plain(text: &str) -> String {
    let signs = [("℃", "°C"), ("、", ", "), ("；", "; "), ("，", ", "), ("（", "("), ("）", ")"), ("：", ": "), ("～", "~"), ("Ω", "Ω")];
    let text = signs.iter().fold(text.to_string(), |text, sign| text.replace(sign.0, sign.1));
    let text = WORDS.iter().fold(text, |text, word| text.replace(word.0, word.1));
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The address of an offer's data sheet, if it has one.
pub fn datasheet(offer: &Offer) -> Option<String> {
    let code = format!("C{}", offer.lcsc);
    let mut answer = agent().get(DETAIL).query("productCode", &code).call().ok()?;
    let value: serde_json::Value = serde_json::from_str(&answer.body_mut().read_to_string().ok()?).ok()?;
    let address = value["result"]["pdfUrl"].as_str()?;
    // Without what follows a `?`, which only tells where one came from.
    let address = address.split('?').next()?;
    address.starts_with("https://").then(|| address.to_string())
}

/// The address a file is really at: GitHub and GitLab show a page about it.
fn direct(address: &str) -> String {
    if let Some(rest) = address.strip_prefix("https://github.com/") {
        return format!("https://raw.githubusercontent.com/{}", rest.replacen("/blob/", "/", 1));
    }
    address.replacen("/-/blob/", "/-/raw/", 1)
}

/// Downloads a file: its name and what is in it.
pub fn download(address: &str) -> Result<(String, Vec<u8>), String> {
    let address = direct(address.trim());
    if !address.starts_with("https://") {
        return Err("The address has to begin with https://".into());
    }
    let mut answer = agent().get(&address).call().map_err(failed)?;
    // A site that makes the file on demand names it here.
    let told = answer.headers().get("content-disposition").and_then(|v| v.to_str().ok());
    let told = told.and_then(|told| told.split("filename=").nth(1));
    let told = told.map(|name| name.split(';').next().unwrap_or(name).trim_matches(['"', ' ']).to_string());
    let path = address.split(['?', '#']).next().unwrap_or_default();
    let name = told.unwrap_or_else(|| path.rsplit('/').next().unwrap_or("part").replace("%20", " "));
    let name = name.rsplit(['/', '\\']).next().unwrap_or("part").to_string();
    let mut bytes = Vec::new();
    let reader = answer.body_mut().as_reader();
    reader.take(MOST + 1).read_to_end(&mut bytes).map_err(|error| format!("The download broke off: {error}"))?;
    if bytes.len() as u64 > MOST {
        return Err("The file is too large to be a part".into());
    }
    Ok((name, bytes))
}

/// A part of the libraries that an offer is, going by the maker's number:
/// that itself, or one that is longer or shorter by what names the package
/// and the packing.
fn symbol_for<'a>(catalogue: &'a Catalogue, name: &str) -> Vec<&'a Entry> {
    let name = name.split(['(', '/', ' ', ',']).next().unwrap_or(name).to_lowercase();
    let mut length = name.len();
    // At least the letters and the number: `ne555` of `ne555dr`.
    let digits = name.rfind(|c: char| c.is_ascii_digit()).map_or(0, |at| at + 1);
    let least = digits.min(name.len()).max(4);
    while length >= least && name.is_char_boundary(length) {
        let start = &name[..length];
        let fits = |entry: &&Entry| {
            entry.sort == Sort::Part && {
                let known = entry.name().to_lowercase();
                // KiCad writes `x` for what is left open.
                known.starts_with(start) || (known.contains('x') && known.len() >= 5 && installed_fits(&known, start))
            }
        };
        let mut found: Vec<&Entry> = catalogue.entries.iter().filter(fits).collect();
        if !found.is_empty() {
            found.sort_by_key(|entry| entry.name().len());
            return found;
        }
        length -= 1;
    }
    Vec::new()
}

/// Whether `name` is one of those `known` stands for, with its `x` open.
fn installed_fits(known: &str, name: &str) -> bool {
    known.len() == name.len()
        && known.chars().zip(name.chars()).all(|(k, n)| k == n || k == 'x')
}

/// The usual footprint of a package as sellers call it: `SOIC-8`, `0603`.
pub fn footprint_for<'a>(catalogue: &'a Catalogue, package: &str, description: &str) -> Option<&'a Entry> {
    let package = package.trim().to_uppercase();
    let digits = |text: &str| -> String { text.chars().filter(char::is_ascii_digit).collect() };
    // Chips are called by their size alone.
    if package.len() == 4 && digits(&package).len() == 4 {
        let words = description.to_lowercase();
        let kind = [("capacitor", "C"), ("inductor", "L"), ("led", "LED"), ("diode", "D"), ("resistor", "R")];
        let known = kind.iter().find(|kind| words.contains(kind.0)).map_or("R", |kind| kind.1);
        let start = format!("{known}_{package}_");
        let mut found: Vec<&Entry> = catalogue
            .entries
            .iter()
            .filter(|e| e.sort == Sort::Footprint && e.library().ends_with("_SMD") && e.name().starts_with(&start))
            .collect();
        found.sort_by_key(|entry| entry.name().len());
        return found.first().copied();
    }
    let package = package.split(['(', ',', '_']).next().unwrap_or_default().trim().to_string();
    let same = [("SOP-", "SOIC-"), ("SO-", "SOIC-"), ("PDIP-", "DIP-"), ("WQFN-", "QFN-"), ("VQFN-", "QFN-"), ("UQFN-", "QFN-"), ("VSSOP-", "MSOP-")];
    let package = same.iter().find(|same| package.starts_with(same.0)).map_or(package.clone(), |same| {
        format!("{}{}", same.1, &package[same.0.len()..])
    });
    let family = FAMILIES
        .iter()
        .filter(|family| package.starts_with(&family.name.to_uppercase()))
        .max_by_key(|family| family.name.len())?;
    let rest = &package[family.name.len()..];
    let pins = digits(rest.split("-EP").next().unwrap_or(rest)).parse().ok().or(family.pins.first().copied())?;
    family.footprints(catalogue, pins).first().copied()
}

/// An offer as a part to use: with the symbol and the footprint of the
/// libraries that fit it, or else with pins that are yet to be named.
pub fn draft_of(catalogue: &Catalogue, offer: &Offer) -> Draft {
    let packaged = footprint_for(catalogue, &offer.package, &offer.description);
    let found = symbol_for(catalogue, &offer.name);
    // One whose own footprint is the package that is sold, before others.
    let fits = |entry: &&&Entry| packaged.is_some_and(|p| p.id == entry.footprint);
    let symbol = found.iter().find(fits).or_else(|| {
        let pins = packaged.map(|footprint| footprint.pins);
        found.iter().find(|entry| pins.is_none_or(|pins| entry.pins == pins || entry.pins + 1 == pins))
    });
    // Of the same package, the symbol's own footprint knows more: which pin
    // the tab is, or whether there is a pad below.
    let own = symbol.and_then(|entry| catalogue.get(Sort::Footprint, &entry.footprint)).filter(|own| {
        packaged.is_some_and(|sold| {
            own.library() == sold.library()
                && own.name().starts_with(sold.name().split('_').next().unwrap_or_default())
        })
    });
    let packaged = own.or(packaged);
    let mut draft = Draft {
        name: as_name(&offer.name),
        about: format!("{}, {}, LCSC C{}", offer.name, offer.package, offer.lcsc),
        symbol: symbol.map(|entry| entry.id.clone()),
        footprint: packaged
            .map(|entry| entry.id.clone())
            .or_else(|| symbol.map(|entry| entry.footprint.clone()))
            .unwrap_or_default(),
        ..Draft::default()
    };
    if draft.symbol.is_none() {
        draft.with_pins(packaged.map_or(0, |footprint| footprint.pins));
    }
    draft
}

/// The parts of the libraries for the words of a search, to put beside what
/// is on sale.
pub fn also_here<'a>(catalogue: &'a Catalogue, text: &str) -> Vec<&'a Entry> {
    catalogue.search(&Filter { text: text.into(), ..Filter::default() })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ANSWER: &str = r#"{"components":[{"lcsc":7593,"mfr":"NE555DR","package":"SOIC-8","is_basic":false,
        "is_preferred":true,"description":"555 Timers","stock":225077,"price":0.1204},
        {"lcsc":1,"mfr":"X","package":"0603","description":"","stock":0,"price":null}]}"#;

    #[test]
    fn an_answer_gives_the_offers() {
        let found = offers(ANSWER).unwrap();
        assert_eq!((found[0].name.as_str(), found[0].stock, found[0].price), ("NE555DR", 225_077, Some(0.1204)));
        assert_eq!(found[1].price, None);
        assert!(offers("<html>").is_err());
        let odd = ANSWER.replace("555 Timers", "0℃~+70℃、555；（x）");
        assert_eq!(offers(&odd).unwrap()[0].description, "0°C~+70°C, 555; (x)");
        let odd = ANSWER.replace("555 Timers", "插件 Fiber Optical Transceivers ROHS").replace("SOIC-8", "弯插,P=2.5mm");
        let odd = &offers(&odd).unwrap()[0];
        assert_eq!(odd.description, "THT Fiber Optical Transceivers ROHS");
        assert_eq!(odd.package, "THT, right angle,P=2.5mm");
    }

    #[test]
    fn a_page_about_a_file_leads_to_the_file() {
        assert_eq!(
            direct("https://github.com/a/b/blob/main/x/Y.kicad_sym"),
            "https://raw.githubusercontent.com/a/b/main/x/Y.kicad_sym"
        );
        assert_eq!(
            direct("https://gitlab.com/k/s/-/blob/master/T.kicad_sym"),
            "https://gitlab.com/k/s/-/raw/master/T.kicad_sym"
        );
        assert!(download("http://example.com/x.zip").unwrap_err().contains("https"));
        assert!(download("file:///etc/passwd").is_err());
    }

    #[test]
    fn an_offer_takes_symbol_and_footprint_from_the_libraries() {
        let catalogue = Catalogue::current();
        if catalogue.get(Sort::Part, "Timer:NE555P").is_none() {
            return;
        }
        let of = |name: &str, package: &str, about: &str| {
            let offer = Offer { name: name.into(), package: package.into(), description: about.into(), ..Offer::default() };
            draft_of(&catalogue, &offer)
        };
        let timer = of("NE555DR", "SOIC-8", "555 Timers");
        assert_eq!(timer.symbol.as_deref(), Some("Timer:NE555D"));
        assert_eq!(timer.footprint, "Package_SO:SOIC-8_3.9x4.9mm_P1.27mm");
        assert_eq!(timer.problem(), None);
        // The tab is a pin of this one, which only its own footprint says.
        let regulator = of("AMS1117-3.3", "SOT-223", "LDO");
        assert_eq!(regulator.symbol.as_deref(), Some("Regulator_Linear:AMS1117-3.3"));
        assert_eq!(regulator.footprint, "Package_TO_SOT_SMD:SOT-223-3_TabPin2");
        let mcu = of("STM32F103C8T6", "LQFP-48(7x7)", "ARM");
        assert_eq!(mcu.symbol.as_deref(), Some("MCU_ST_STM32F1:STM32F103C8Tx"), "{mcu:?}");
        assert!(mcu.footprint.contains("LQFP-48"), "{mcu:?}");
        let resistor = of("0603WAF1002T5E", "0603", "Chip Resistor");
        assert_eq!(resistor.footprint, "Resistor_SMD:R_0603_1608Metric");
        // One that no library has gets pins to name.
        let unknown = of("QQZ99118", "TSSOP-16", "Something");
        assert_eq!((unknown.symbol.clone(), unknown.pins.len()), (None, 16), "{unknown:?}");
    }
}
