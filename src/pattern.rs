//! Поисковые шаблоны, которые можно выгрузить: собранными они занимают мегабайты, а письма приходят редко.

use std::sync::{Arc, Mutex};

use regex::Regex;

/// Собранные шаблоны: адрес описания и сам шаблон.
static READY: Mutex<Vec<(usize, Arc<Regex>)>> = Mutex::new(Vec::new());

/// Описание шаблона, хранится в `static`.
pub struct Pattern(pub &'static str);

impl Pattern {
    /// Собирает шаблон при первом обращении. Адрес служит ключом, поэтому только `static`.
    pub fn get(&'static self) -> Arc<Regex> {
        let key = self as *const Pattern as usize;
        let mut ready = READY.lock().unwrap();
        if let Some((_, regex)) = ready.iter().find(|(k, _)| *k == key) {
            return regex.clone();
        }
        let regex = Arc::new(Regex::new(self.0).unwrap());
        ready.push((key, regex.clone()));
        regex
    }
}

/// Освободить память. Кто сейчас ищет, спокойно закончит; следующее письмо соберёт шаблоны заново.
pub fn forget() {
    *READY.lock().unwrap() = Vec::new();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn works_after_forgetting() {
        static DIGITS: Pattern = Pattern(r"\d+");
        static LETTERS: Pattern = Pattern(r"[a-z]+");
        let held = DIGITS.get();
        forget();
        assert_eq!(held.find("ab12").unwrap().as_str(), "12");
        assert_eq!(DIGITS.get().find("ab12").unwrap().as_str(), "12");
        assert_eq!(LETTERS.get().find("ab12").unwrap().as_str(), "ab");
    }
}
