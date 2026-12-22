//! «Ловец кодов»: ловит коды подтверждения из почты и копирует их.
#![recursion_limit = "512"]

pub mod accounts;
pub mod ai;
pub mod agent;
pub mod api;
pub mod browse;
pub mod clues;
pub mod config;
pub mod error;
pub mod extract;
pub mod feed;
pub mod files;
pub mod http;
pub mod imap;
pub mod ipc;
pub mod lang;
pub mod mail;
pub mod net;
pub mod oauth;
pub mod pattern;
pub mod popup;
pub mod providers;
pub mod send;
#[cfg(windows)]
pub mod setup;
pub mod store;
pub mod translate;
pub mod update;
pub mod util;
pub mod vault;
#[cfg_attr(windows, path = "win.rs")]
#[cfg_attr(not(windows), path = "unix.rs")]
pub mod sys;
pub mod window;
