//! Общий список писем из нескольких ящиков и папок, новые сверху.

use std::collections::VecDeque;

use serde_json::Value;

use crate::error::{Error, Result};
use crate::util::parallel;

/// Откуда список берёт письма.
pub trait Source: Send + Sync {
    /// UID от новых к старым.
    fn search(&self, address: &str, folder: &str) -> Result<Vec<u32>>;
    fn headers(&self, address: &str, folder: &str, uids: &[u32]) -> Result<Vec<Value>>;
}

struct Part {
    address: String,
    folder: String,
    uids: VecDeque<u32>,
    ready: VecDeque<Value>,
}

/// next() сливает источники по дате и отдаёт следующую страницу.
pub struct Feed {
    source: Box<dyn Source>,
    parts: Vec<Part>,
    pub errors: Vec<(String, Error)>,
    pub total: usize,
}

/// Одна ошибка на ящик, последняя.
pub fn put_error(errors: &mut Vec<(String, Error)>, address: &str, error: Error) {
    match errors.iter_mut().find(|(a, _)| a == address) {
        Some(row) => row.1 = error,
        None => errors.push((address.into(), error)),
    }
}

fn date(item: &Value) -> i64 {
    item["date"].as_i64().unwrap_or(0)
}

const WORKERS: usize = 8;

impl Feed {
    pub fn new(places: &[(String, String)], source: Box<dyn Source>) -> Feed {
        // папки одного ящика читаем по очереди, ящики одновременно
        let mut accounts: Vec<(&str, Vec<&str>)> = Vec::new();
        for (address, folder) in places {
            match accounts.iter_mut().find(|(a, _)| a == address) {
                Some((_, folders)) => folders.push(folder),
                None => accounts.push((address, vec![folder])),
            }
        }
        let found = parallel(&accounts, WORKERS, |(address, folders)| {
            folders.iter().map(|folder| (*address, *folder, source.search(address, folder))).collect::<Vec<_>>()
        });
        let (mut parts, mut errors) = (Vec::new(), Vec::new());
        for (address, folder, result) in found.into_iter().flatten() {
            match result {
                Ok(uids) if uids.is_empty() => {}
                Ok(uids) => parts.push(Part {
                    address: address.into(), folder: folder.into(), uids: uids.into(), ready: VecDeque::new(),
                }),
                Err(error) => put_error(&mut errors, address, error), // один ящик не должен прятать остальные
            }
        }
        let total = parts.iter().map(|p: &Part| p.uids.len()).sum();
        Feed { source, parts, errors, total }
    }

    pub fn left(&self) -> usize {
        self.parts.iter().map(|p| p.uids.len() + p.ready.len()).sum()
    }

    pub fn next(&mut self, limit: usize) -> Vec<Value> {
        // в каждом источнике держим не меньше страницы: иначе порядок по дате собьётся
        let fetched = parallel(&self.parts, WORKERS, |part| {
            let mut uids = part.uids.clone();
            let mut items: Vec<Value> = Vec::new();
            while !uids.is_empty() && part.ready.len() + items.len() < limit {
                let count = (limit - part.ready.len() - items.len()).min(uids.len());
                let chunk: Vec<u32> = uids.drain(..count).collect();
                match self.source.headers(&part.address, &part.folder, &chunk) {
                    Ok(rows) => items.extend(rows),
                    Err(error) => return (VecDeque::new(), items, Some(error)),
                }
            }
            (uids, items, None)
        });
        for (part, (uids, items, error)) in self.parts.iter_mut().zip(fetched) {
            part.uids = uids;
            for mut item in items {
                item["account"] = part.address.as_str().into();
                item["folder"] = part.folder.as_str().into();
                part.ready.push_back(item);
            }
            if let Some(error) = error {
                put_error(&mut self.errors, &part.address, error);
            }
        }

        // внутри источника порядок сервера, между источниками по дате
        let mut order: Vec<(i64, usize)> = Vec::new();
        for (index, part) in self.parts.iter().enumerate() {
            order.extend(part.ready.iter().map(|item| (date(item), index)));
        }
        order.sort_by_key(|(date, _)| std::cmp::Reverse(*date));
        let mut page: Vec<Value> =
            order.iter().take(limit).filter_map(|(_, index)| self.parts[*index].ready.pop_front()).collect();
        page.sort_by_key(|item| std::cmp::Reverse(date(item)));
        page
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    struct Fake {
        broken: &'static str,
    }

    const DATES: &[(&str, &[(u32, i64)])] = &[("a", &[(5, 50), (4, 40), (3, 10)]), ("b", &[(9, 45), (8, 20)])];

    impl Source for Fake {
        fn search(&self, address: &str, _: &str) -> Result<Vec<u32>> {
            if address == self.broken {
                return Err(Error::Abort);
            }
            let rows = DATES.iter().find(|(a, _)| *a == address).unwrap().1;
            Ok(rows.iter().map(|(uid, _)| *uid).collect())
        }

        fn headers(&self, address: &str, _: &str, uids: &[u32]) -> Result<Vec<Value>> {
            let rows = DATES.iter().find(|(a, _)| *a == address).unwrap().1;
            Ok(rows.iter().filter(|(uid, _)| uids.contains(uid)).map(|(uid, date)| json!({"uid": uid, "date": date})).collect())
        }
    }

    fn feed(broken: &'static str) -> Feed {
        Feed::new(&[("a".into(), "IN".into()), ("b".into(), "IN".into())], Box::new(Fake { broken }))
    }

    #[test]
    fn pages_are_merged_by_date() {
        let mut feed = feed("");
        let pages: Vec<Vec<i64>> = (0..4).map(|_| feed.next(2).iter().map(date).collect()).collect();
        assert_eq!(pages, [vec![50, 45], vec![40, 20], vec![10], vec![]]);
        assert_eq!((feed.total, feed.left()), (5, 0));
    }

    #[test]
    fn one_broken_box_does_not_hide_others() {
        let mut feed = feed("a");
        let page = feed.next(10);
        assert_eq!(page.iter().map(|i| i["account"].as_str().unwrap()).collect::<Vec<_>>(), ["b", "b"]);
        assert_eq!(feed.errors, [("a".to_string(), Error::Abort)]);
    }
}
