//! Bounded device-only file handoff. Never added to the HTTP router.
//! Chunks are ordered, scoped to one stream and never expose a path to JS.
use super::{IpcRequest, IpcResponse, STANDARD, Verb};
use base64::Engine as _;
use serde_json::json;
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

pub(super) struct Transfer {
    root: PathBuf,
    pending: Option<(String, NamedTempFile)>,
}

impl Transfer {
    pub fn new(root: &Path) -> std::io::Result<Self> {
        let root = root.canonicalize()?;
        let dir = root.join("transfer");
        if dir.exists() {
            if dir.symlink_metadata()?.is_symlink() || !dir.is_dir() {
                return Err(std::io::ErrorKind::InvalidData.into());
            }
            // Only app-owned staging files, including interrupted copies.
            fs::remove_dir_all(&dir)?;
        }
        fs::create_dir(&dir)?;
        Ok(Self {
            root,
            pending: None,
        })
    }

    pub fn handle(&mut self, v: IpcRequest) -> IpcResponse {
        let (status, payload) = match self.apply(v) {
            Ok(()) => (200, json!({"ok":true})),
            Err(detail) => (400, json!({"detail":detail})),
        };
        IpcResponse {
            status,
            headers: [("content-type".into(), "application/json".into())].into(),
            body_b64: STANDARD.encode(payload.to_string()),
        }
    }

    fn apply(&mut self, v: IpcRequest) -> Result<(), &'static str> {
        let invalid = "文件传输不完整，请重试";
        let io = "本机暂存失败，请检查可用空间";
        let [api, action, ext, id, total, offset] = v.path.as_slice() else {
            return Err(invalid);
        };
        if api != "api"
            || action != "transfer"
            || !matches!(v.method, Verb::Post)
            || v.query.is_some()
            || v.edition.is_some()
            || id.len() != 32
            || !id.bytes().all(|b| b.is_ascii_hexdigit())
            || !matches!(ext.as_str(), "zip" | "json" | "docx")
        {
            return Err(invalid);
        }
        let size = total.parse::<u64>().map_err(|_| invalid)?;
        if size == 0 || size > crate::store::OFFLINE_MAX_BOOK {
            return Err("单次传输上限为 160 MiB");
        }
        let key = format!("{ext}/{id}/{size}");
        let dir = self.root.join("transfer");
        if offset == "finish" {
            let (previous, file) = self.pending.take().ok_or(invalid)?;
            if v.body_b64.is_some()
                || previous != key
                || file.as_file().metadata().map_err(|_| io)?.len() != size
            {
                return Err(invalid);
            }
            if ext == "zip" {
                return crate::library::package::import(&self.root, file.as_file());
            }
            file.persist_noclobber(dir.join(format!("{id}.{ext}")))
                .map_err(|_| io)?;
            return Ok(());
        }
        let at = offset.parse::<u64>().map_err(|_| invalid)?;
        let body = v.body_b64.ok_or(invalid)?;
        if body.is_empty() || body.len() > 65536 {
            return Err(invalid);
        }
        let data = STANDARD.decode(body).map_err(|_| invalid)?;
        if at >= size || data.len() as u64 > size - at {
            return Err(invalid);
        }
        if at == 0 {
            self.pending = Some((key.clone(), NamedTempFile::new_in(dir).map_err(|_| io)?));
        }
        let (previous, file) = self.pending.as_mut().ok_or(invalid)?;
        if *previous != key || file.as_file().metadata().map_err(|_| io)?.len() != at {
            return Err(invalid);
        }
        file.write_all(&data).map_err(|_| io)
    }
}

#[test]
fn mobile_transfer_requires_exact_length_and_stream() {
    let temp = tempfile::tempdir().unwrap();
    let mut t = Transfer::new(temp.path()).unwrap();
    let id = "1".repeat(32);
    let packet = |ext: &str, at: &str| {
        let mut val = json!({"method":"POST","path":["api","transfer",ext,id,"4",at]});
        if at != "finish" {
            val["body_b64"] = json!(STANDARD.encode("ab"));
        }
        serde_json::from_value(val).unwrap()
    };
    assert!(t.apply(packet("exe", "0")).is_err());
    t.apply(packet("json", "0")).unwrap();
    assert!(t.apply(packet("docx", "2")).is_err());
    assert!(t.apply(packet("json", "1")).is_err());
    assert!(t.apply(packet("json", "finish")).is_err());
    for offset in ["0", "2", "finish"] {
        t.apply(packet("json", offset)).unwrap();
    }
    assert!(t.apply(packet("json", "finish")).is_err());
    assert_eq!(
        fs::read(temp.path().join(format!("transfer/{id}.json"))).unwrap(),
        b"abab"
    );
}
