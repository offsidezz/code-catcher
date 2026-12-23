//! Мелочи системы: строки, время, шифрование паролей.

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use base64::prelude::{Engine, BASE64_STANDARD};

use crate::error::{Error, Result};

#[cfg(windows)]
pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

pub fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

/// Записать файл целиком или не трогать старый.
pub fn write_atomic(path: &Path, data: &[u8]) -> std::io::Result<()> {
    // у фона и окна свои временные файлы: иначе один подменил бы недописанное другим
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    std::fs::write(&tmp, data)?;
    // файл на миг может держать антивирус или соседний процесс
    for _ in 0..20 {
        match std::fs::rename(&tmp, path) {
            Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
                std::thread::sleep(std::time::Duration::from_millis(15))
            }
            result => return result,
        }
    }
    std::fs::rename(tmp, path)
}

// ---------------- шифрование ----------------
/// Windows DPAPI: расшифрует только этот же пользователь на этом же компьютере.
#[cfg(windows)]
fn guard(data: &[u8], protect: bool) -> Result<Vec<u8>> {
    use std::ptr::null;
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{CryptProtectData, CryptUnprotectData, CRYPT_INTEGER_BLOB};
    let source = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
    let mut target = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
    unsafe {
        let ok = if protect {
            CryptProtectData(&source, null(), null(), null(), null(), 0, &mut target)
        } else {
            CryptUnprotectData(&source, std::ptr::null_mut(), null(), null(), null(), 0, &mut target)
        };
        if ok == 0 {
            return Err(Error::text("Windows не смогла расшифровать пароль, подключите ящик заново"));
        }
        let result = std::slice::from_raw_parts(target.pbData, target.cbData as usize).to_vec();
        LocalFree(target.pbData as _);
        Ok(result)
    }
}

/// Mac и Linux: ключ лежит рядом, читать его может только хозяин компьютера.
#[cfg(not(windows))]
fn guard(data: &[u8], protect: bool) -> Result<Vec<u8>> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let path = crate::config::data_dir()?.join("key.bin");
    if protect && !path.exists() {
        let mut key = [0; 32];
        getrandom::fill(&mut key).map_err(|_| Error::text("Система не дала случайных чисел"))?;
        // чужой ключ не перезаписываем: его мог только что создать соседний процесс
        if let Ok(mut file) = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&path) {
            file.write_all(&key)?;
            file.sync_all()?;
        }
    }
    let key: [u8; 32] = std::fs::read(path)?.try_into().map_err(|_| Error::text("Сохранённый пароль повреждён, подключите ящик заново"))?;
    if protect {
        crate::vault::lock_with(&key, data)
    } else {
        crate::vault::open_with(&key, data).ok_or_else(|| Error::text("Сохранённый пароль повреждён, подключите ящик заново"))
    }
}

pub fn seal_bytes(data: &[u8]) -> Result<Vec<u8>> {
    guard(data, true)
}

pub fn unseal_bytes(data: &[u8]) -> Result<Vec<u8>> {
    guard(data, false)
}

pub fn seal(text: &str) -> Result<String> {
    Ok(BASE64_STANDARD.encode(guard(text.as_bytes(), true)?))
}

pub fn unseal(secret: &str) -> Result<String> {
    let broken = || Error::text("Сохранённый пароль повреждён, подключите ящик заново");
    let data = BASE64_STANDARD.decode(secret.trim()).map_err(|_| broken())?;
    String::from_utf8(guard(&data, false)?).map_err(|_| broken())
}

// ---------------- время ----------------
pub const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

struct Local {
    year: i32,
    month: usize,
    day: i32,
    weekday: usize,
    clock: [i32; 3],
    /// Сдвиг от UTC в минутах.
    offset: i64,
}

#[cfg(windows)]
fn local(unix: i64) -> Local {
    use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows_sys::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToFileTime, SystemTimeToTzSpecificLocalTime};
    const EPOCH_1601: i64 = 11_644_473_600;
    let ticks = ((unix + EPOCH_1601) * 10_000_000) as u64;
    let start = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
    unsafe {
        let (mut utc, mut here, mut back): (SYSTEMTIME, SYSTEMTIME, FILETIME) = std::mem::zeroed();
        FileTimeToSystemTime(&start, &mut utc);
        SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut here);
        SystemTimeToFileTime(&here, &mut back);
        let ticks = (back.dwHighDateTime as i64) << 32 | back.dwLowDateTime as i64;
        Local {
            year: here.wYear as i32, month: here.wMonth as usize - 1, day: here.wDay as i32, weekday: here.wDayOfWeek as usize,
            clock: [here.wHour, here.wMinute, here.wSecond].map(i32::from), offset: (ticks / 10_000_000 - EPOCH_1601 - unix) / 60,
        }
    }
}

#[cfg(not(windows))]
fn local(unix: i64) -> Local {
    let t = unsafe {
        let mut t: libc::tm = std::mem::zeroed();
        libc::localtime_r(&(unix as libc::time_t), &mut t);
        t
    };
    Local {
        year: t.tm_year + 1900, month: t.tm_mon as usize, day: t.tm_mday, weekday: t.tm_wday as usize,
        clock: [t.tm_hour, t.tm_min, t.tm_sec], offset: t.tm_gmtoff as i64 / 60,
    }
}

/// День для команды SEARCH SINCE: 05-Dec-2026.
pub fn imap_day(unix: i64) -> String {
    let t = local(unix);
    format!("{:02}-{}-{}", t.day, MONTHS[t.month], t.year)
}

/// Дата для заголовка письма.
pub fn mail_date(unix: i64) -> String {
    let t = local(unix);
    let [hour, minute, second] = t.clock;
    let sign = if t.offset < 0 { '-' } else { '+' };
    format!(
        "{}, {:02} {} {} {hour:02}:{minute:02}:{second:02} {sign}{:02}{:02}",
        DAYS[t.weekday], t.day, MONTHS[t.month], t.year, t.offset.abs() / 60, t.offset.abs() % 60
    )
}

/// `17-Jul-1996 02:44:25 -0700` из ответа INTERNALDATE.
pub fn parse_internal_date(text: &str) -> Option<i64> {
    let mut words = text.split_whitespace();
    let (date, time, zone) = (words.next()?, words.next()?, words.next()?);
    let mut date = date.split('-');
    let day: i64 = date.next()?.parse().ok()?;
    let month = date.next()?;
    let month = MONTHS.iter().position(|m| m.eq_ignore_ascii_case(month))? as i64 + 1;
    let year: i64 = date.next()?.parse().ok()?;
    let clock: Vec<i64> = time.split(':').map_while(|x| x.parse().ok()).collect();
    let [hour, minute, second] = clock[..] else { return None };
    let shift: i64 = zone.get(1..)?.parse().ok()?;
    let shift = (shift / 100 * 60 + shift % 100) * 60 * if zone.starts_with('-') { -1 } else { 1 };
    // число дней от 1970 года (алгоритм Говарда Хиннанта)
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
    Some(days * 86_400 + hour * 3600 + minute * 60 + second - shift)
}

/// Разложить работу по нескольким потокам, сохранив порядок ответов.
pub fn parallel<T: Sync, R: Send>(items: &[T], workers: usize, work: impl Fn(&T) -> R + Sync) -> Vec<R> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;

    if items.len() <= 1 {
        return items.iter().map(work).collect();
    }
    let next = AtomicUsize::new(0);
    let done: Mutex<Vec<(usize, R)>> = Mutex::new(Vec::with_capacity(items.len()));
    std::thread::scope(|scope| {
        for _ in 0..workers.min(items.len()) {
            scope.spawn(|| loop {
                let index = next.fetch_add(1, Ordering::Relaxed);
                let Some(item) = items.get(index) else { break };
                let result = work(item);
                done.lock().unwrap().push((index, result));
            });
        }
    });
    let mut done = done.into_inner().unwrap();
    done.sort_by_key(|(index, _)| *index);
    done.into_iter().map(|(_, result)| result).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        assert_eq!(parse_internal_date("17-Jul-1996 02:44:25 -0700"), Some(837_596_665));
        assert_eq!(parse_internal_date(" 1-Jan-1970 00:00:00 +0000"), Some(0));
        assert_eq!(parse_internal_date("29-Feb-2024 12:00:00 +0300"), Some(1_709_197_200));
        assert_eq!(parse_internal_date("мусор"), None);
    }

    #[test]
    fn secrets_round_trip() {
        let sealed = seal("пароль").unwrap();
        assert!(!sealed.contains("пароль"));
        assert_eq!(unseal(&sealed).unwrap(), "пароль");
        assert!(unseal("AAAA").is_err());
    }
}
