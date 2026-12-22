//! Окошко с кодом: что в нём показать. Рисует его каждая система по-своему.

pub const TITLE: &str = "Ловец кодов";

/// Что сделать по нажатию кнопки окошка.
pub type Act = std::sync::Arc<dyn Fn() + Send + Sync>;

#[derive(Clone, Default)]
pub struct Popup {
    /// Крупная строка: код, сайт или тема письма.
    pub code: String,
    pub title: String,
    pub subtitle: String,
    /// Главная кнопка: надпись и действие. Без неё просто сообщение.
    pub main: Option<(String, Act)>,
    /// Вторая кнопка вместо «Закрыть».
    pub second: Option<(String, Act)>,
    pub sound_kind: String,
    pub seconds: u64,
    pub colors: [[u8; 3]; 3], // фон, текст, акцент
    pub corner: String,
    pub sound: bool,
}

impl Popup {
    /// Размер крупной строки: длинная должна поместиться.
    pub fn code_size(&self) -> i32 {
        match self.code.chars().count() {
            0..=11 => 40,
            12..=17 => 27,
            _ => 18,
        }
    }
}

pub fn rgb(color: &str) -> [u8; 3] {
    let part = |at: usize| color.get(at..at + 2).and_then(|x| u8::from_str_radix(x, 16).ok()).unwrap_or(0);
    [part(1), part(3), part(5)]
}

/// Чужим программам отдаём только сайты и почтовые ссылки.
pub fn safe_link(url: &str) -> bool {
    let lower = url.to_lowercase();
    ["http://", "https://", "mailto:"].iter().any(|scheme| lower.starts_with(scheme))
}

/// Чёрные или белые буквы на этом цвете.
pub fn is_light(color: [u8; 3]) -> bool {
    color.iter().map(|c| *c as u32).sum::<u32>() > 420
}
