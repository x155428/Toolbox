//! 数据库模块。
//!
//! 文件结构：
//! - `sqlite_sys`      — 运行时加载 sqlite3.dll 的 FFI 绑定（自研，避免 bundled 编译问题）
//! - `connection`      — 路径计算、目录创建、连接打开
//! - `schema`          — 建表 SQL、PRAGMA user_version 版本检查
//! - `catalog_repo`    — catalog_node 表 CRUD 与默认种子数据
//! - `resource_repo`   — resource / resource_entry 表 CRUD（资源实体与目录绑定）
//!
//! 数据库位置：`<exe_dir>/db/workspace.db`
//! DLL 搜索路径：`<exe_dir>/db/sqlite3.dll` → `<exe_dir>/sqlite3.dll` → PATH

pub mod catalog_repo;
pub mod connection;
pub mod note_repo;
pub mod resource_repo;
pub mod schema;
pub mod settings_repo;
pub mod sqlite_sys;

pub use connection::{db_exists, db_path, init_database};
