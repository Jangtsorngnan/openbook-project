mod cli;
use clap::{Parser, Subcommand};
use openbook_server::auth::set_password;
use openbook_server::store::import_site_book;
use openbook_server::upload::DEFAULT_UPSTREAM_REPO;
use openbook_server::{AppConfig, AppState, build_router};
use std::env;
use std::fs;
use std::io::{self, IsTerminal, Read};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

const VERSION_STR: &str = concat!("OpenBook Project ", env!("CARGO_PKG_VERSION"));

#[derive(Parser)]
#[command(name = "openbook-server", version = VERSION_STR, about = "OpenBook Project Rust Backend")]
struct Cli {
    /// Path to the existing frontend assets.
    #[arg(long, global = true)]
    web_dir: Option<PathBuf>,
    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Subcommand)]
enum Commands {
    /// 启动本地 OpenBook HTTP 服务
    Serve {
        #[arg(long, default_value = "127.0.0.1")]
        host: String,
        #[arg(long, default_value_t = 8787)]
        port: u16,
        /// 仅站内副本模式，不自动挂载旁边的本机工作区书库
        #[arg(long)]
        site_only: bool,
        /// 显式指定本机工作区书库目录（默认自动探测同级 ../openbook-library）
        #[arg(long)]
        library_dir: Option<PathBuf>,
        /// 启动后自动打开浏览器书架
        #[arg(long)]
        open: bool,
    },
    /// 设置或更新管理员密码（写入 data/account.json）
    Password,
    /// 预检单本书籍；加 --apply 才导入站内未公开副本
    Import(cli::ImportArgs),
    /// 交互式预检及确认导入
    ImportInteractive,
    /// 预检贡献包，不写入书库
    Preflight { bundle: PathBuf, #[arg(long)] data: Option<PathBuf> },
    /// 按清单逐本预检；加 --apply 才导入站内未公开副本
    Batch(cli::BatchArgs),
}

fn resolve_app_root() -> PathBuf {
    if let Ok(cwd) = env::current_dir() {
        for root in [cwd.clone(), cwd.join("APP"), cwd.join("app")] {
            if root.join("web").join("index.html").is_file() {
                return root;
            }
        }
    }
    if let Ok(exe) = env::current_exe() {
        let mut cur = exe.parent();
        while let Some(dir) = cur {
            if dir.join("web").join("index.html").is_file() {
                return dir.to_path_buf();
            }
            cur = dir.parent();
        }
    }
    env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

fn is_loopback_host(host: &str) -> bool {
    matches!(host, "127.0.0.1" | "::1" | "localhost")
}

fn looks_like_library_dir(dir: &Path, app_root: &Path) -> bool {
    if dir.join("Skill").join("SKILL.md").is_file() {
        return true;
    }
    if fs::canonicalize(dir).ok() == fs::canonicalize(app_root).ok() {
        return false;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    entries.filter_map(|e| e.ok()).any(|e| {
        let p = e.path();
        p.is_dir() && p.join("数据").join("原文").is_dir()
    })
}

fn detect_workspace(app_root: &Path, cli_dir: Option<PathBuf>) -> Result<Option<PathBuf>, String> {
    if let Some(dir) = cli_dir {
        if !dir.is_dir() {
            return Err(format!("指定的 --library-dir 不是有效目录：{}", dir.display()));
        }
        return Ok(Some(fs::canonicalize(&dir).unwrap_or(dir)));
    }
    if let Ok(env_dir) = env::var("OBL_LIBRARY_DIR") {
        let trimmed = env_dir.trim();
        if !trimmed.is_empty() {
            let p = PathBuf::from(trimmed);
            if !p.is_dir() {
                return Err(format!("OBL_LIBRARY_DIR 不是有效目录：{}", p.display()));
            }
            return Ok(Some(fs::canonicalize(&p).unwrap_or(p)));
        }
    }

    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(parent) = app_root.parent() {
        candidates.push(parent.join("openbook-library"));
        candidates.push(parent.join("书库"));
        if let Some(grandparent) = parent.parent() {
            candidates.push(grandparent.join("openbook-library"));
            candidates.push(grandparent.join("书库"));
        }
    }
    candidates.push(app_root.to_path_buf());
    for candidate in candidates {
        if candidate.is_dir() && looks_like_library_dir(&candidate, app_root) {
            return Ok(Some(fs::canonicalize(&candidate).unwrap_or(candidate)));
        }
    }
    Ok(None)
}

fn already_running(host: &str, port: u16) -> bool {
    let addr = format!("{}:{}", if host == "::1" { "[::1]" } else { "127.0.0.1" }, port);
    let Ok(sock_addr) = addr.parse::<SocketAddr>() else {
        return false;
    };
    let Ok(mut stream) = TcpStream::connect_timeout(&sock_addr, Duration::from_secs(1)) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
    let req = format!(
        "GET / HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n\r\n",
        port
    );
    if io::Write::write_all(&mut stream, req.as_bytes()).is_err() {
        return false;
    }
    let mut buf = vec![0u8; 4096];
    let n = stream.read(&mut buf).unwrap_or(0);
    let head = String::from_utf8_lossy(&buf[..n]);
    let headers = head.split("\r\n\r\n").next().unwrap_or("");
    let version = format!("x-openbook-version: {}", env!("CARGO_PKG_VERSION"));
    headers.lines().any(|line| line.eq_ignore_ascii_case("x-openbook-backend: rust"))
        && headers.lines().any(|line| line.eq_ignore_ascii_case(&version))
}

fn lock_site_data(data_dir: &Path) -> Result<fs::File, String> {
    fs::create_dir_all(data_dir).map_err(|e| format!("无法创建数据目录：{e}"))?;
    let path = data_dir.join(".openbook-server.lock");
    if fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err("拒绝符号链接服务锁".into());
    }
    let file = fs::OpenOptions::new().read(true).write(true).create(true).truncate(false)
        .open(path).map_err(|e| format!("无法打开数据目录锁：{e}"))?;
    file.try_lock().map_err(|e| format!("同一数据目录可能已有 OpenBook 服务运行；请先关闭旧服务：{e}"))?;
    Ok(file)
}

fn open_browser(url: &str) {
    println!("书架地址 {}", url);
    #[cfg(target_os = "windows")]
    {
        let _ = Command::new("cmd").args(["/C", "start", "", url]).spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = Command::new("open").arg(url).spawn();
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let _ = Command::new("xdg-open").arg(url).spawn();
    }
}

fn run_password_cmd(data_dir: &Path) -> Result<(), String> {
    let account_path = data_dir.join("account.json");
    let pwd = if let Ok(v) = env::var("OBL_ADMIN_PASSWORD") {
        v
    } else if !io::stdin().is_terminal() {
        let mut s = String::new();
        io::stdin()
            .read_to_string(&mut s)
            .map_err(|e| format!("读取标准输入失败：{}", e))?;
        s.lines().next().unwrap_or("").to_string()
    } else {
        let p1 = rpassword::prompt_password("管理员新密码（12 至 200 个字符，输入时不显示） ")
            .map_err(|e| format!("读取密码失败：{}", e))?;
        let p2 = rpassword::prompt_password("再输入一次 ")
            .map_err(|e| format!("读取确认密码失败：{}", e))?;
        if p1 != p2 {
            return Err("两次密码不一致".to_string());
        }
        p1
    };
    set_password(&account_path, &pwd)?;
    println!("管理员密码已设置。打开书架，点右上角管理员登录。");
    Ok(())
}

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "openbook_server=info".into()),
        )
        .init();

    let cli = Cli::parse();
    let web_override = cli.web_dir.clone().or_else(|| env::var_os("OBL_WEB_DIR").map(PathBuf::from));
    let (app_root, web_dir) = match web_override {
        Some(path) => {
            let web = fs::canonicalize(&path).unwrap_or(path);
            let parent = web.parent().filter(|p| !p.as_os_str().is_empty())
                .map(Path::to_path_buf).unwrap_or_else(resolve_app_root);
            (parent, web)
        }
        None => {
            let root = resolve_app_root();
            let web = root.join("web");
            (root, web)
        }
    };
    let data_dir = env::var("OBL_DATA")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| app_root.join("data"));

    let cmd = cli.command.unwrap_or(Commands::Serve {
        host: "127.0.0.1".to_string(),
        port: 8787,
        site_only: false,
        library_dir: None,
        open: false,
    });

    match cmd {
        Commands::ImportInteractive => match cli::import_interactive(&data_dir) {
            Ok(failed) => if failed { std::process::exit(2); },
            Err(e) => { eprintln!("{}", e); std::process::exit(1); }
        },
        Commands::Preflight { bundle, data } => match openbook_server::contributions::run(data.as_deref().unwrap_or(&data_dir), &bundle) {
            Ok((report, code)) => { println!("{}", serde_json::to_string_pretty(&report).expect("serialize report")); std::process::exit(i32::from(code)); },
            Err(e) => { eprintln!("{}", e); std::process::exit(1); }
        },
        Commands::Import(args) => match cli::import(&data_dir, args) {
            Ok(failed) => if failed { std::process::exit(2); },
            Err(e) => { eprintln!("{}", e); std::process::exit(1); }
        },
        Commands::Batch(args) => match cli::batch(&data_dir, args) {
            Ok(failed) => if failed { std::process::exit(2); },
            Err(e) => { eprintln!("{}", e); std::process::exit(1); }
        },
        Commands::Password => {
            if let Err(err) = run_password_cmd(&data_dir) {
                eprintln!("{}", err);
                std::process::exit(1);
            }
        }
        Commands::Serve {
            host,
            port,
            site_only,
            library_dir,
            open,
        } => {
            if !web_dir.join("index.html").is_file() || !web_dir.join("offline-worker.js").is_file() {
                eprintln!("未找到现有前端资源，请通过 --web-dir 或 OBL_WEB_DIR 指定 web 目录");
                std::process::exit(1);
            }
            let legacy_books = env::var("OBL_BOOKS_DIR").unwrap_or_default();
            let direct = !legacy_books.trim().is_empty();
            if site_only && direct {
                eprintln!("站内模式与 OBL_BOOKS_DIR 不能同时使用");
                std::process::exit(1);
            }

            let books_dir = if direct {
                let p = PathBuf::from(legacy_books.trim());
                if !p.is_dir() {
                    eprintln!("OBL_BOOKS_DIR 不是有效目录：{}", p.display());
                    std::process::exit(1);
                }
                fs::canonicalize(&p).unwrap_or(p)
            } else {
                data_dir.join("books")
            };

            let workspace = if !site_only && !direct && is_loopback_host(&host) {
                match detect_workspace(&app_root, library_dir) {
                    Ok(ws) => ws,
                    Err(e) => {
                        eprintln!("{}", e);
                        std::process::exit(1);
                    }
                }
            } else {
                None
            };

            let display_host = if host == "::" || host == "::1" {
                "[::1]"
            } else {
                "127.0.0.1"
            };
            let url = format!("http://{}:{}/", display_host, port);
            if open && is_loopback_host(&host) && already_running(&host, port) {
                println!("当前版本的 Rust 开放书库已在运行，正在打开书架。");
                open_browser(&url);
                return;
            }

            let bind_str = if host.contains(':') && !host.starts_with('[') {
                format!("[{}]:{}", host, port)
            } else {
                format!("{}:{}", host, port)
            };
            let listener = match tokio::net::TcpListener::bind(&bind_str).await {
                Ok(l) => l,
                Err(e) => {
                    eprintln!("无法监听 {}：{}。若旧 Python 或旧 Rust 仍在运行，请先停止旧服务。", bind_str, e);
                    std::process::exit(1);
                }
            };

            // Bind before any data operation, so an occupied old Python port never seeds or writes data.
            let _data_lock = if direct { None } else {
                match lock_site_data(&data_dir) {
                    Ok(lock) => Some(lock),
                    Err(e) => { eprintln!("{}", e); std::process::exit(1); }
                }
            };

            // Auto-import demo/ as public site book `sample` on first startup
            if !direct {
                let has_site_book = fs::read_dir(&books_dir)
                    .ok()
                    .map(|rd| {
                        rd.filter_map(|e| e.ok())
                            .any(|e| e.path().join("book.json").is_file())
                    })
                    .unwrap_or(false);
                let demo_dir = app_root.join("demo");
                if !has_site_book && demo_dir.join("数据").join("原文").is_dir() {
                    if let Err(e) = import_site_book(
                        &demo_dir,
                        &books_dir,
                        &data_dir,
                        "sample",
                        "山谷来信",
                        "开放书库",
                        "V1",
                        "C001",
                        0,
                        true,
                    ) {
                        eprintln!("导入示例书失败：{}", e);
                    }
                }
            }

            let upstream_repo = env::var("OBL_UPSTREAM_LIBRARY_REPO")
                .ok()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| DEFAULT_UPSTREAM_REPO.to_string());

            let state = AppState::from_config(AppConfig {
                app_root: app_root.clone(),
                web_dir,
                data_dir,
                books_dir,
                workspace: workspace.clone(),
                direct,
                upstream_repo,
                command_runner: None,
                embedder: None,
            });
            // Indexing is lazy: never warm private books or download models at service startup.
            let router = build_router(state);

            println!("OpenBook Rust 服务已启动：{}", url);
            if let Some(ws) = &workspace {
                println!("本机工作区书库：{}", ws.display());
            } else if site_only {
                println!("运行模式：仅站内副本（--site-only）");
            }
            if open {
                open_browser(&url);
            }

            if let Err(e) = axum::serve(
                listener,
                router.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await
            {
                eprintln!("服务运行异常：{}", e);
                std::process::exit(1);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::detect_workspace;
    use std::fs;
    use tempfile::TempDir;

    #[test]
    fn test_detect_workspace_from_rust_subdir_and_standalone() {
        let tmp = TempDir::new().unwrap();
        let lib = tmp.path().join("openbook-library");
        fs::create_dir_all(lib.join("示例书").join("数据").join("原文")).unwrap();

        // Case 1: running inside openbook-project/rust/ (grandparent sibling ../../openbook-library)
        let nested_rust = tmp.path().join("openbook-project").join("rust");
        fs::create_dir_all(&nested_rust).unwrap();
        let found_nested = detect_workspace(&nested_rust, None).unwrap();
        assert_eq!(
            found_nested.as_deref(),
            Some(fs::canonicalize(&lib).unwrap().as_path())
        );

        // Case 2: running from standalone sibling directory (../openbook-library)
        let standalone = tmp.path().join("standalone-server");
        fs::create_dir_all(&standalone).unwrap();
        let found_standalone = detect_workspace(&standalone, None).unwrap();
        assert_eq!(
            found_standalone.as_deref(),
            Some(fs::canonicalize(&lib).unwrap().as_path())
        );
    }
}
