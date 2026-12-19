mod db;
mod storage;

pub use db::Database;

/// Максимальный размер значения в байтах
pub const MAX_VALUE: usize = 1024 * 1024;
