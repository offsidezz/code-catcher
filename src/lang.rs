//! Язык программы. Тексты в коде русские, переводы лежат в ui/lang/*.json: {"текст": "перевод"}, вместо меняющихся частей {}.

use std::collections::HashMap;
use std::sync::RwLock;

use crate::config::{text, Settings};

pub const LANGUAGES: &[&str] = &["ru", "en", "uk", "es", "pt", "de", "fr", "tr", "zh"];

#[derive(Default)]
struct Book {
    exact: HashMap<String, String>,
    patterns: Vec<(Vec<String>, String)>,
}

static BOOK: RwLock<Option<(String, Book)>> = RwLock::new(None);

/// Язык из настроек; «auto»: как в системе, а если такого нет, английский.
pub fn choose(settings: &Settings) -> String {
    let wanted = text(settings, "language");
    let code = if wanted == "auto" { crate::sys::language() } else { wanted.to_string() };
    let code = code.split(['-', '_']).next().unwrap_or_default().to_lowercase();
    let code = if ["be", "kk"].contains(&code.as_str()) { "ru".into() } else { code };
    if LANGUAGES.contains(&code.as_str()) { code } else { "en".into() }
}

pub fn set(code: &str) {
    if BOOK.read().unwrap().as_ref().is_some_and(|(now, _)| now == code) {
        return;
    }
    let mut book = Book::default();
    if let Some(data) = crate::files::get(&format!("/lang/{code}.json")) {
        let rows: HashMap<String, String> = serde_json::from_slice(&data).unwrap_or_default();
        for (from, to) in rows {
            if from.contains("{}") {
                book.patterns.push((from.split("{}").map(str::to_string).collect(), to));
            } else {
                book.exact.insert(from, to);
            }
        }
        // сначала более точные образцы
        book.patterns.sort_by_key(|(parts, _)| std::cmp::Reverse(parts.iter().map(String::len).sum::<usize>()));
    }
    *BOOK.write().unwrap() = Some((code.into(), book));
}

/// Части текста на местах {}.
fn holes<'a>(text: &'a str, parts: &[String]) -> Option<Vec<&'a str>> {
    let mut rest = text.strip_prefix(parts[0].as_str())?;
    let mut found = Vec::new();
    for (index, part) in parts.iter().enumerate().skip(1) {
        let at = if index + 1 == parts.len() { rest.len().checked_sub(part.len()).filter(|_| rest.ends_with(part.as_str()))? } else { rest.find(part.as_str())? };
        found.push(&rest[..at]);
        rest = &rest[at + part.len()..];
    }
    rest.is_empty().then_some(found)
}

pub fn tr(text: &str) -> String {
    let guard = BOOK.read().unwrap();
    let Some((_, book)) = guard.as_ref() else { return text.into() };
    if let Some(ready) = book.exact.get(text) {
        return ready.clone();
    }
    for (parts, to) in &book.patterns {
        if let Some(values) = holes(text, parts) {
            // вставки тоже бывают нашими фразами: «Нет связи (сервер не ответил вовремя)»
            return values.iter().fold(to.clone(), |out, value| {
                out.replacen("{}", book.exact.get(*value).map_or(value, |v| v.as_str()), 1)
            });
        }
    }
    text.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn holes_are_found() {
        let parts = |s: &str| s.split("{}").map(str::to_string).collect::<Vec<_>>();
        assert_eq!(holes("Нет связи (сбой)", &parts("Нет связи ({})")), Some(vec!["сбой"]));
        assert_eq!(holes("1 из 20", &parts("{} из {}")), Some(vec!["1", "20"]));
        assert_eq!(holes("Нет связи", &parts("Нет связи ({})")), None);
    }

    #[test]
    fn every_language_is_complete() {
        let read = |code: &str| -> HashMap<String, String> {
            serde_json::from_slice(&crate::files::get(&format!("/lang/{code}.json")).unwrap()).unwrap()
        };
        let english = read("en");
        for code in &LANGUAGES[2..] {
            let book = read(code);
            let missing: Vec<_> = english.keys().filter(|k| !book.contains_key(*k)).collect();
            assert!(missing.is_empty(), "{code}: {missing:?}");
            for (from, to) in &book {
                assert_eq!(from.matches("{}").count(), to.matches("{}").count(), "{code}: {from}");
            }
        }
    }
}
