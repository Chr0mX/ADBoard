//! Files, confined to ADBoard's Files folder. `push_file` takes a file already in the folder and `pull_file` saves into
//! its `Downloads`; `read_file` is the one tool that gives a file's bytes to the client. All need a Global Admin; what
//! changes something also needs `ADBOARD_MCP_CONTROL=1`. `list_device_files` lists a phone, for Full Admin on the whole
//! phone.

use super::errors::{short, Code, ToolError, ToolResult};
use super::read::reply;
use super::{Caller, Context, Server};
use crate::access::Level;
use crate::device_ops::{device_path, host_path, numbered_name, Conflict};
use base64::Engine as _;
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

/// Most entries `list_device_files` answers with.
const MAX_DEVICE_ENTRIES: usize = 500;
const DEFAULT_DEVICE_ENTRIES: usize = 200;

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReadFileArgs {
    /// A file inside the Files folder, such as Recordings/serial/1.mp4.
    pub path: String,
    /// utf8 (default; refused for a file that is not text) or base64.
    pub encoding: Option<String>,
    /// Where to start, in bytes.
    #[serde(default)]
    pub offset: u64,
    /// The most bytes wanted. ADBoard's inline limit still applies (4 MiB unless set otherwise).
    pub max_bytes: Option<u64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DeleteFileArgs {
    /// A file inside the Files folder. Folders are not deleted.
    pub path: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RenameFileArgs {
    /// The file as it is now, inside the Files folder.
    pub path: String,
    /// Its new path inside the Files folder. The folder has to be there.
    pub new_path: String,
    /// Replace a file that has the new name. Without it that is refused.
    #[serde(default)]
    pub overwrite: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DeviceFilesArgs {
    pub device_id: String,
    /// A folder on the phone, as a full path; /sdcard when left out.
    pub path: Option<String>,
    /// 1 to 500; 200 when left out.
    pub limit: Option<usize>,
    /// How many to skip, for the next page.
    #[serde(default)]
    pub offset: usize,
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

/// A plain file inside the Files folder. A link is refused even when it points inside: acting on it would act on
/// something else than what was named.
fn plain_file(root: &Path, rel: &str) -> Result<PathBuf, ToolError> {
    let path = inside(root, rel)?;
    let named = root.join(rel.trim_start_matches(['/', '\\']));
    let meta = std::fs::symlink_metadata(&named).map_err(|_| ToolError::not_found("No such file in Files."))?;
    if meta.file_type().is_symlink() {
        return Err(ToolError::invalid("that is a link, not a file"));
    }
    if !meta.is_file() {
        return Err(ToolError::invalid("that is not a file"));
    }
    Ok(path)
}

/// `length` bytes of the file from `offset`, and the SHA-256 of all of it.
fn read_range(path: &Path, offset: u64, length: u64) -> Result<(Vec<u8>, String), ToolError> {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    let mut file = std::fs::File::open(path).map_err(|_| ToolError::internal())?;
    let mut hash = Sha256::new();
    let mut part = Vec::new();
    let mut at = 0u64;
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer).map_err(|_| ToolError::internal())?;
        if read == 0 {
            break;
        }
        hash.update(&buffer[..read]);
        let (from, to) = (offset.max(at), (offset + length).min(at + read as u64));
        if from < to {
            part.extend_from_slice(&buffer[(from - at) as usize..(to - at) as usize]);
        }
        at += read as u64;
    }
    Ok((part, hash.finalize().iter().map(|byte| format!("{byte:02x}")).collect()))
}

/// A range of a text file as text: it starts and ends at a whole character. Gives the bytes skipped at the start.
fn as_text(part: &[u8], offset: u64, at_end: bool) -> Result<(usize, &str), ToolError> {
    let binary = || ToolError::invalid("that part of the file is not text: use encoding base64");
    // A range may begin inside a character: go on to the next one.
    let skip = if offset == 0 { 0 } else { part.iter().take(3).take_while(|b| (**b & 0xC0) == 0x80).count() };
    let part = &part[skip..];
    let text = match std::str::from_utf8(part) {
        Ok(text) => text,
        // Or end inside one, which the next range begins with.
        Err(error) if error.error_len().is_none() && !at_end => std::str::from_utf8(&part[..error.valid_up_to()]).map_err(|_| binary())?,
        Err(_) => return Err(binary()),
    };
    if text.contains('\0') {
        return Err(binary());
    }
    Ok((skip, text))
}

async fn read(cx: &Context, caller: &Caller, args: ReadFileArgs) -> ToolResult {
    cx.admin(caller, "mcp read_file")?;
    let text = match args.encoding.as_deref().unwrap_or("utf8") {
        "utf8" => true,
        "base64" => false,
        _ => return Err(ToolError::invalid("encoding is utf8 or base64")),
    };
    cx.throttle(caller, "mcp-read-file", 60)?;
    let limits = caller.settings.limits;
    let root = cx.files_root();
    let (path, offset, wanted) = (args.path, args.offset, args.max_bytes.unwrap_or(limits.max_inline_bytes).clamp(1, limits.max_inline_bytes));
    let result = blocking(move || {
        let file = plain_file(&root, &path)?;
        let total = std::fs::metadata(&file).map_err(|_| ToolError::internal())?.len();
        if total > limits.max_file_bytes {
            return Err(ToolError::invalid(format!("the file is larger than the {} byte limit", limits.max_file_bytes)));
        }
        if offset > total {
            return Err(ToolError::invalid(format!("offset is past the end: the file has {total} bytes")));
        }
        let (part, sha256) = read_range(&file, offset, wanted.min(total - offset))?;
        let (start, content, bytes) = if text {
            let (skip, content) = as_text(&part, offset, offset + part.len() as u64 >= total)?;
            (offset + skip as u64, content.to_string(), content.len() as u64)
        } else {
            (offset, base64::engine::general_purpose::STANDARD.encode(&part), part.len() as u64)
        };
        Ok(json!({
            "path": path,
            "totalBytes": total,
            "offset": start,
            "bytesRead": bytes,
            "eof": start + bytes >= total,
            "sha256": sha256,
            "encoding": if text { "utf8" } else { "base64" },
            "content": content,
        }))
    })
    .await?;
    Ok(CallToolResult::structured(result))
}

fn delete(root: &Path, rel: &str) -> Result<(), ToolError> {
    if crate::device_ops::is_root_rel(rel) {
        return Err(ToolError::invalid("the Files folder itself is not deleted"));
    }
    let file = plain_file(root, rel)?;
    std::fs::remove_file(file).map_err(|_| ToolError::new(Code::Unavailable, "The file could not be deleted."))
}

/// Move a file inside the Files folder. Says whether it replaced one.
fn rename(root: &Path, from: &str, to: &str, overwrite: bool) -> Result<bool, ToolError> {
    let source = plain_file(root, from)?;
    let target = inside(root, to)?;
    let name = to.rsplit(['/', '\\']).next().unwrap_or_default();
    // The strictest rules on every system: the folder may move to Windows.
    crate::host_files::valid_host_filename(name, true).map_err(|why| ToolError::invalid(format!("that name cannot be used: {why}")))?;
    let there = std::fs::symlink_metadata(root.join(to.trim_start_matches(['/', '\\']))).ok();
    if let Some(meta) = &there {
        if !meta.is_file() {
            return Err(ToolError::invalid("there is a folder or a link with that name"));
        }
        if !overwrite {
            return Err(ToolError::new(Code::Conflict, "There is a file with that name. Pass overwrite: true to replace it."));
        }
    }
    if !target.parent().is_some_and(Path::is_dir) {
        return Err(ToolError::not_found("No such folder in Files."));
    }
    let moved = || ToolError::new(Code::Unavailable, "The file could not be renamed.");
    if overwrite {
        std::fs::rename(&source, &target).map_err(|_| moved())?;
    } else {
        // A link fails when the name was taken meanwhile; a rename would replace the file. Not every disk has links.
        match std::fs::hard_link(&source, &target) {
            Ok(()) => std::fs::remove_file(&source).map_err(|_| moved())?,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => return Err(ToolError::new(Code::Conflict, "There is a file with that name.")),
            Err(_) => std::fs::rename(&source, &target).map_err(|_| moved())?,
        }
    }
    Ok(there.is_some())
}

/// One line of the device's listing: `name\tdir\tsize\tmtime\tpermissions` (older agents leave out the last).
fn device_entry(line: &str, with_permissions: bool) -> Option<Value> {
    let columns = if with_permissions { 4 } else { 3 };
    let mut from_right = line.rsplitn(columns + 1, '\t');
    let permissions = if with_permissions { from_right.next() } else { None };
    let (mtime, size, dir) = (from_right.next()?, from_right.next()?, from_right.next()?);
    let name = from_right.next()?;
    let kind = match permissions.and_then(|p| p.chars().next()) {
        Some('l') => "link",
        Some('d') => "dir",
        _ if dir == "1" => "dir",
        _ => "file",
    };
    Some(json!({ "name": name, "kind": kind, "size": size.parse::<u64>().ok(), "mtime": mtime.parse::<i64>().ok(), "permissions": permissions }))
}

async fn device_files(cx: &Context, caller: &Caller, args: DeviceFilesArgs) -> ToolResult {
    // `Level::Admin` checks the whole phone: files are not a virtual display's.
    let device = cx.online_phone(caller, &args.device_id, Level::Admin, "mcp list_device_files").await?;
    super::apps::android_only(&device)?;
    let path = args.path.unwrap_or_else(|| "/sdcard".into());
    if path.len() > 1000 || path.chars().any(char::is_control) {
        return Err(ToolError::invalid("the path has a control character or is too long"));
    }
    device_path(&path).map_err(ToolError::invalid)?;
    let limit = args.limit.unwrap_or(DEFAULT_DEVICE_ENTRIES);
    if limit == 0 || limit > MAX_DEVICE_ENTRIES {
        return Err(ToolError::invalid("limit is 1 to 500"));
    }
    cx.throttle(caller, &format!("mcp-device-files:{}", device.id), 30)?;
    let listed = super::apps::command(cx, &device, "filesDetail", Some(path.clone()), None, false).await?;
    let with_permissions = listed.lines().next().is_some_and(|l| l.split('\t').count() >= 5);
    let all: Vec<Value> = listed.lines().filter_map(|line| device_entry(line, with_permissions)).collect();
    let total = all.len();
    let page: Vec<Value> = all.into_iter().skip(args.offset).take(limit).collect();
    Ok(CallToolResult::structured(json!({
        "deviceId": device.id,
        "path": path,
        "total": total,
        "offset": args.offset,
        "returned": page.len(),
        "truncated": args.offset.saturating_add(page.len()) < total,
        "entries": page,
    })))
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

    #[tool(description = "A file from ADBoard's Files folder, as text or base64, all of it or a range (offset, maxBytes). sha256 is of the whole file. Needs a Global Admin.")]
    async fn read_file(&self, Parameters(args): Parameters<ReadFileArgs>, context: RequestContext<RoleServer>) -> CallToolResult {
        reply(async { read(&self.cx, &caller(&context)?, args).await }.await)
    }

    #[tool(description = "Delete one file from ADBoard's Files folder. This cannot be undone. Needs a Global Admin.")]
    async fn delete_file(&self, Parameters(args): Parameters<DeleteFileArgs>, context: RequestContext<RoleServer>) -> CallToolResult {
        reply(
            async {
                let caller = caller(&context)?;
                self.cx.admin(&caller, "mcp delete_file")?;
                let (root, path) = (self.cx.files_root(), args.path);
                let gone = path.clone();
                blocking(move || delete(&root, &gone)).await?;
                Ok(CallToolResult::structured(json!({ "deleted": true, "path": path })))
            }
            .await,
        )
    }

    #[tool(description = "Rename or move a file inside ADBoard's Files folder. A file with the new name is only replaced with overwrite: true. Needs a Global Admin.")]
    async fn rename_file(&self, Parameters(args): Parameters<RenameFileArgs>, context: RequestContext<RoleServer>) -> CallToolResult {
        reply(
            async {
                let caller = caller(&context)?;
                self.cx.admin(&caller, "mcp rename_file")?;
                let root = self.cx.files_root();
                let (from, to) = (args.path.clone(), args.new_path.clone());
                let replaced = blocking(move || rename(&root, &from, &to, args.overwrite)).await?;
                Ok(CallToolResult::structured(json!({ "path": args.path, "newPath": args.new_path, "replaced": replaced })))
            }
            .await,
        )
    }

    #[tool(description = "The files in a folder of an Android phone: name, kind, size, time changed and permissions. Needs Full Admin on the whole phone.")]
    async fn list_device_files(&self, Parameters(args): Parameters<DeviceFilesArgs>, context: RequestContext<RoleServer>) -> CallToolResult {
        reply(async { device_files(&self.cx, &caller(&context)?, args).await }.await)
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
