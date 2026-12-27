//! Files, confined to ADBoard's Files folder. Nothing is sent through MCP itself: `push_file` takes a file already in
//! the folder, `pull_file` saves into its `Downloads`. All need a Global Admin; the two that write also need
//! `ADBOARD_MCP_CONTROL=1`.

use super::errors::{short, Code, ToolError, ToolResult};
use super::read::reply;
use super::{Caller, Context, Server};
use crate::access::Level;
use crate::device_ops::{device_path, host_path, numbered_name, Conflict};
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::CallToolResult;
use rmcp::schemars::JsonSchema;
use rmcp::service::{RequestContext, RoleServer};
use rmcp::{tool, tool_router};
use serde::Deserialize;
use serde_json::{json, Value};
use std::io::Write;
use std::path::{Path, PathBuf};

/// Most entries `list_files` answers with.
const MAX_ENTRIES: usize = 500;

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ListFilesArgs {
    /// A folder inside the Files folder, such as Screenshots. The top when left out.
    #[serde(default)]
    pub dir: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PushArgs {
    pub device_id: String,
    /// A file inside the Files folder, such as APKs/app.apk.
    pub file: String,
    /// The folder on the phone; /sdcard/Download/ when left out.
    pub dest_dir: Option<String>,
    /// If the name is taken on the phone: rename (default), overwrite or skip.
    pub conflict: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PullArgs {
    pub device_id: String,
    /// The file's full path on the phone.
    pub remote_path: String,
}

fn caller(context: &RequestContext<RoleServer>) -> Result<Caller, ToolError> {
    super::caller_of(context).map_err(|_| ToolError::forbidden("Not signed in."))
}

/// `rel` inside the Files folder. Anything that leads outside (`..`, an absolute path, a link) is refused.
fn inside(root: &Path, rel: &str) -> Result<PathBuf, ToolError> {
    let outside = || ToolError::invalid("that path is not inside the Files folder");
    if Path::new(rel).is_absolute() || rel.starts_with(['/', '\\']) || rel.contains(':') {
        return Err(outside());
    }
    host_path(root, rel).map_err(|_| outside())
}

fn list(root: &Path, dir: &str) -> ToolResult {
    let folder = inside(root, dir)?;
    let read =
        std::fs::read_dir(&folder).map_err(|_| ToolError::not_found("No such folder in Files."))?;
    let prefix = dir.trim_end_matches('/');
    let mut entries: Vec<Value> = read
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            // Links are left out: they could point anywhere.
            let meta = std::fs::symlink_metadata(entry.path()).ok()?;
            if meta.file_type().is_symlink() {
                return None;
            }
            let path = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}/{name}")
            };
            Some(json!({ "name": name, "path": path, "dir": meta.is_dir(), "size": meta.len() }))
        })
        .collect();
    entries.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    let total = entries.len();
    entries.truncate(MAX_ENTRIES);
    Ok(CallToolResult::structured(
        json!({ "entries": entries, "total": total }),
    ))
}

/// A plain file in the Files folder, no larger than `max`.
pub(super) fn read_for_push(root: &Path, rel: &str, max: u64) -> Result<(String, Vec<u8>), ToolError> {
    let path = inside(root, rel)?;
    let meta =
        std::fs::metadata(&path).map_err(|_| ToolError::not_found("No such file in Files."))?;
    if !meta.is_file() {
        return Err(ToolError::invalid("that is not a file"));
    }
    if meta.len() > max {
        return Err(ToolError::invalid(format!(
            "the file is larger than the {max} byte limit"
        )));
    }
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| ToolError::invalid("unreadable file name"))?
        .to_string();
    let bytes = std::fs::read(&path).map_err(|_| ToolError::internal())?;
    Ok((name, bytes))
}

/// Copy a pulled file into `Downloads` under its own name, or `name (2)` and so on. Never writes over anything, and
/// never through a link: the file must be new.
fn keep_download(
    root: &Path,
    name: &str,
    from: &Path,
    max: u64,
) -> Result<(String, u64), ToolError> {
    let size = std::fs::metadata(from)
        .map_err(|_| ToolError::internal())?
        .len();
    if size > max {
        return Err(ToolError::invalid(format!(
            "the file is larger than the {max} byte limit"
        )));
    }
    let folder = inside(root, "Downloads")?;
    let mut source = std::fs::File::open(from).map_err(|_| ToolError::internal())?;
    for n in 1..100 {
        let candidate = if n == 1 {
            name.to_string()
        } else {
            numbered_name(name, n)
        };
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(folder.join(&candidate))
        {
            Ok(mut file) => {
                std::io::copy(&mut source, &mut file)
                    .and_then(|_| file.flush())
                    .map_err(|_| ToolError::internal())?;
                return Ok((format!("Downloads/{candidate}"), size));
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => return Err(ToolError::internal()),
        }
    }
    Err(ToolError::invalid(
        "too many files with that name in Downloads",
    ))
}

pub(super) async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, ToolError> + Send + 'static,
) -> Result<T, ToolError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|_| ToolError::internal())?
}

async fn push(cx: &Context, caller: &Caller, args: PushArgs) -> ToolResult {
    cx.admin(caller, "mcp push_file")?;
    let device = cx
        .online_phone(caller, &args.device_id, Level::Admin, "mcp push_file")
        .await?;
    let conflict = match args.conflict.as_deref() {
        None | Some("rename") => Conflict::Rename,
        Some("overwrite") => Conflict::Overwrite,
        Some("skip") => Conflict::Skip,
        Some(_) => return Err(ToolError::invalid("conflict is rename, overwrite or skip")),
    };
    let mut dest = args.dest_dir.unwrap_or_else(|| "/sdcard/Download/".into());
    device_path(&dest).map_err(ToolError::invalid)?;
    if !dest.ends_with('/') {
        dest.push('/');
    }
    let (root, file, max) = (
        cx.files_root(),
        args.file,
        caller.settings.limits.max_file_bytes,
    );
    let (name, bytes) = blocking(move || read_for_push(&root, &file, max)).await?;
    let response = cx
        .state
        .push_file(
            std::slice::from_ref(&device.id),
            &name,
            &dest,
            &bytes,
            conflict,
        )
        .await
        .map_err(|message| ToolError::new(Code::Unavailable, short(&message)))?;
    match response.results.into_iter().next() {
        Some(result) if result.ok => Ok(CallToolResult::structured(
            json!({ "ok": true, "deviceId": device.id, "bytes": bytes.len(), "output": result.output.map(|o| short(&o)) }),
        )),
        result => Err(ToolError::new(
            Code::Unavailable,
            short(
                &result
                    .and_then(|r| r.error)
                    .unwrap_or_else(|| "the phone did not take the file".into()),
            ),
        )),
    }
}

async fn pull(cx: &Context, caller: &Caller, args: PullArgs) -> ToolResult {
    cx.admin(caller, "mcp pull_file")?;
    let device = cx
        .online_phone(caller, &args.device_id, Level::Admin, "mcp pull_file")
        .await?;
    device_path(&args.remote_path).map_err(ToolError::invalid)?;
    let (name, staged) = cx
        .state
        .pull_file(&device.id, &args.remote_path)
        .await
        .map_err(|message| ToolError::new(Code::Unavailable, short(&message)))?;
    if crate::host_files::valid_host_filename(&name, cfg!(windows)).is_err() {
        return Err(ToolError::invalid(
            "that file's name cannot be used on this computer",
        ));
    }
    let (root, max) = (cx.files_root(), caller.settings.limits.max_file_bytes);
    let (path, size) = blocking(move || keep_download(&root, &name, staged.path(), max)).await?;
    Ok(CallToolResult::structured(
        json!({ "ok": true, "deviceId": device.id, "file": path, "bytes": size }),
    ))
}

#[tool_router(router = file_tools, vis = "pub(super)")]
impl Server {
    #[tool(
        description = "Files in ADBoard's Files folder on this computer. Needs a Global Admin.",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn list_files(
        &self,
        Parameters(args): Parameters<ListFilesArgs>,
        context: RequestContext<RoleServer>,
    ) -> CallToolResult {
        reply(
            async {
                self.cx.admin(&caller(&context)?, "mcp list_files")?;
                let root = self.cx.files_root();
                blocking(move || list(&root, &args.dir)).await
            }
            .await,
        )
    }

    #[tool(
        description = "Copy a file from the Files folder to a phone. Needs a Global Admin.",
        annotations(destructive_hint = true, open_world_hint = false)
    )]
    async fn push_file(
        &self,
        Parameters(args): Parameters<PushArgs>,
        context: RequestContext<RoleServer>,
    ) -> CallToolResult {
        reply(async { push(&self.cx, &caller(&context)?, args).await }.await)
    }

    #[tool(
        description = "Copy a file from a phone into the Files folder's Downloads. Needs a Global Admin.",
        annotations(destructive_hint = false, open_world_hint = false)
    )]
    async fn pull_file(
        &self,
        Parameters(args): Parameters<PullArgs>,
        context: RequestContext<RoleServer>,
    ) -> CallToolResult {
        reply(async { pull(&self.cx, &caller(&context)?, args).await }.await)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder() -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "adboard-mcp-files-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(root.join("Downloads")).unwrap();
        std::fs::write(root.join("Downloads/a.txt"), b"hello").unwrap();
        root
    }

    #[test]
    fn nothing_outside_the_files_folder_can_be_named() {
        let root = folder();
        let outside = std::env::temp_dir().join(format!(
            "adboard-mcp-secret-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::write(&outside, b"secret").unwrap();
        for bad in [
            "../secret",
            "Downloads/../../x",
            outside.to_str().unwrap(),
            "/etc/passwd",
            "\\\\host\\share",
            "C:\\x",
        ] {
            assert_eq!(
                read_for_push(&root, bad, 100).unwrap_err().code,
                Code::InvalidArgs,
                "{bad}"
            );
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&outside, root.join("Downloads/link")).unwrap();
            std::os::unix::fs::symlink(std::env::temp_dir(), root.join("away")).unwrap();
            let name = format!("away/{}", outside.file_name().unwrap().to_str().unwrap());
            for bad in ["Downloads/link", name.as_str()] {
                assert_eq!(
                    read_for_push(&root, bad, 100).unwrap_err().code,
                    Code::InvalidArgs,
                    "{bad}"
                );
            }
            let listed = list(&root, "Downloads")
                .unwrap()
                .structured_content
                .unwrap();
            assert_eq!(listed["total"], 1, "the link is not listed");
            assert!(list(&root, "away").is_err());
        }
        let _ = std::fs::remove_file(outside);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn sizes_are_capped_and_downloads_never_overwrite_or_follow_links() {
        let root = folder();
        assert_eq!(
            read_for_push(&root, "Downloads/a.txt", 5).unwrap().1,
            b"hello"
        );
        assert_eq!(
            read_for_push(&root, "Downloads/a.txt", 4).unwrap_err().code,
            Code::InvalidArgs
        );

        let pulled = root.join("pulled.tmp");
        std::fs::write(&pulled, b"new contents").unwrap();
        assert_eq!(
            keep_download(&root, "a.txt", &pulled, 4).unwrap_err().code,
            Code::InvalidArgs
        );
        assert_eq!(
            keep_download(&root, "a.txt", &pulled, 100).unwrap().0,
            "Downloads/a (2).txt"
        );
        assert_eq!(
            std::fs::read(root.join("Downloads/a.txt")).unwrap(),
            b"hello"
        );
        #[cfg(unix)]
        {
            let target = std::env::temp_dir().join(format!(
                "adboard-mcp-target-{}",
                uuid::Uuid::new_v4().simple()
            ));
            std::os::unix::fs::symlink(&target, root.join("Downloads/b.txt")).unwrap();
            assert_eq!(
                keep_download(&root, "b.txt", &pulled, 100).unwrap().0,
                "Downloads/b (2).txt"
            );
            assert!(
                !target.exists(),
                "a link with nothing behind it is not written through"
            );
        }
        let _ = std::fs::remove_dir_all(root);
    }
}
