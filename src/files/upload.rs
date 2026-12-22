use super::{Ui, copy_with_progress, join, replace};
use anyhow::{Context, Result, ensure};
use russh_sftp::{client::SftpSession, protocol::OpenFlags};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::UNIX_EPOCH,
};
use tokio::{fs, sync::oneshot};

#[derive(Copy, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Choice {
    Overwrite,
    Skip,
    Cancel,
}

struct Pending {
    token: u64,
    reply: oneshot::Sender<(Choice, bool)>,
}

// One pending question per session. Replies bypass the serial file worker,
// which is waiting here while SSH terminal input and output continue.
#[derive(Default, Clone)]
pub(crate) struct Prompts(Arc<Mutex<Option<Pending>>>);

impl Prompts {
    pub(crate) fn answer(&self, token: u64, choice: Choice, apply_all: bool) {
        let mut slot = self.0.lock().unwrap();
        if let Some(pending) = slot.take_if(|p| p.token == token) {
            let _ = pending.reply.send((choice, apply_all));
        }
    }
    async fn ask(&self, ui: &Ui, mut detail: serde_json::Value) -> (Choice, bool) {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let token = NEXT.fetch_add(1, Ordering::Relaxed);
        let (reply, rx) = oneshot::channel();
        *self.0.lock().unwrap() = Some(Pending { token, reply });
        detail["token"] = json!(token);
        ui.emit("uploadConflict", detail);
        rx.await.unwrap_or((Choice::Cancel, false))
    }
}

#[derive(Default, Serialize)]
pub(super) struct Summary {
    pub uploaded: usize,
    overwritten: usize,
    cancelled: bool,
    pub created: usize,
    merged: usize,
    skipped: usize,
    failed: usize,
}

struct Folder {
    entries: Box<fs::ReadDir>,
    remote: String,
}

enum Outcome {
    Uploaded { overwritten: bool, total: u64 },
    Cancelled,
    Folder { folder: Folder, created: bool },
    Skipped(&'static str),
}

// Junctions, directory symlinks and other reparse points can lead outside
// the selected tree or back to a parent. Inspect the entry without following it.
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;

async fn visit(
    ui: &Ui,
    s: &SftpSession,
    src: &Path,
    parent: &str,
    policy: &mut Option<Choice>,
) -> Result<Outcome> {
    let name = src
        .file_name()
        .and_then(|n| n.to_str())
        .context("无法上传驱动器根目录或无效名称")?;
    let dest = join(parent, name, true)?;
    let meta = fs::symlink_metadata(src)
        .await
        .context("无法读取本地文件信息")?;
    if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 || meta.is_symlink() {
        return Ok(Outcome::Skipped("不跟随本地链接、目录联接或其他重解析点"));
    }
    if meta.is_dir() {
        let entries = fs::read_dir(src).await.context("无法打开本地目录")?;
        // Create before enumerating children to preserve empty folders. SFTP v3
        // can report an existing directory as a generic mkdir failure.
        let created = match s.create_dir(dest.as_str()).await {
            Ok(()) => true,
            Err(error) => match s.symlink_metadata(dest.as_str()).await {
                Ok(m) if m.is_dir() => false,
                Ok(m) if m.is_symlink() => {
                    return Ok(Outcome::Skipped("不跟随远端符号链接，已跳过整个子目录"));
                }
                Ok(_) => return Ok(Outcome::Skipped("远端同名项不是目录，已跳过整个子目录")),
                Err(_) => return Err(error).context("无法创建或验证远端目录"),
            },
        };
        return Ok(Outcome::Folder {
            folder: Folder {
                entries: Box::new(entries),
                remote: dest,
            },
            created,
        });
    }
    if !meta.is_file() {
        return Ok(Outcome::Skipped("仅上传普通文件和目录"));
    }
    let input = fs::File::open(src).await.context("无法打开本地文件")?;
    let info = input.metadata().await?;
    let total = info.len();
    let flags = OpenFlags::WRITE | OpenFlags::CREATE | OpenFlags::EXCLUDE;
    match s.open_with_flags(dest.as_str(), flags).await {
        Ok(file) => {
            copy_with_progress(ui, name, total, input, file)
                .await
                .context("上传中断，远端文件可能不完整")?;
            Ok(Outcome::Uploaded {
                overwritten: false,
                total,
            })
        }
        Err(e) => {
            let Ok(existing) = s.symlink_metadata(dest.as_str()).await else {
                return Err(e).context("无法创建远端文件，请检查权限或是否重名");
            };
            if !existing.is_regular() {
                return Ok(Outcome::Skipped("同名项为目录、链接或特殊文件，已跳过"));
            }
            let choice = if let Some(choice) = *policy {
                choice
            } else {
                let modified = info
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_secs());
                let (choice,all)=ui.uploads.ask(ui,json!({
                    "local":src.to_string_lossy(),"path":dest,"localSize":total,"remoteSize":existing.size,
                    "localTime":modified,"remoteTime":existing.mtime
                })).await;
                if all {
                    *policy = Some(choice)
                }
                choice
            };
            match choice {
                Choice::Skip => return Ok(Outcome::Skipped("远端已有同名文件，保留原内容")),
                Choice::Cancel => return Ok(Outcome::Cancelled),
                Choice::Overwrite => {}
            }
            replace::remote(s, parent, &dest, &existing, total, async move |file| {
                copy_with_progress(ui, name, total, input, file)
                    .await
                    .context("上传临时文件失败，已保留原文件")
            })
            .await?;
            Ok(Outcome::Uploaded {
                overwritten: true,
                total,
            })
        }
    }
}

pub(super) async fn tree(
    ui: &Ui,
    s: &SftpSession,
    sources: Vec<PathBuf>,
    dir: &str,
) -> Result<Summary> {
    ensure!(!sources.is_empty(), "没有可上传的文件或文件夹");
    let mut summary = Summary::default();
    let mut policy = None;
    let mut stack = Vec::<Folder>::new();
    let mut roots = sources.into_iter();
    // Keep one iterator per active directory, never the entire local tree.
    loop {
        let (src, parent) = if let Some(top) = stack.last_mut() {
            match top.entries.next_entry().await {
                Ok(Some(item)) => (item.path(), top.remote.as_str()),
                result => {
                    if let Err(error) = result {
                        summary.failed += 1;
                        ui.emit(
                            "uploadFailed",
                            json!({"dir":top.remote,"name":"读取目录","reason":error.to_string()}),
                        );
                    }
                    stack.pop();
                    continue;
                }
            }
        } else if let Some(src) = roots.next() {
            (src, dir)
        } else {
            break;
        };
        let name = src.file_name().unwrap_or_default().to_string_lossy();
        ui.emit(
            "uploadStart",
            json!({"name":name,"dir":parent,"uploaded":summary.uploaded}),
        );
        match visit(ui, s, &src, parent, &mut policy).await {
            Ok(Outcome::Uploaded { overwritten, total }) => {
                summary.uploaded += 1;
                if overwritten {
                    summary.overwritten += 1;
                }
                ui.emit(
                    "complete",
                    json!({"name":name,"total":total,"overwritten":overwritten}),
                );
            }
            Ok(Outcome::Cancelled) => {
                summary.cancelled = true;
                ui.emit("uploadCancelled", true);
                break;
            }
            Ok(Outcome::Folder { folder, created }) => {
                if created {
                    summary.created += 1
                } else {
                    summary.merged += 1
                }
                ui.emit("uploadFolder", json!({"created":created}));
                stack.push(folder);
            }
            Ok(Outcome::Skipped(reason)) => {
                summary.skipped += 1;
                ui.emit("uploadSkipped", json!({"reason":reason}));
            }
            Err(error) => {
                summary.failed += 1;
                ui.emit("uploadFailed", json!({"reason":format!("{error:#}")}));
            }
        }
    }
    Ok(summary)
}
