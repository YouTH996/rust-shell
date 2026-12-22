use super::{
    SftpSession, Ui, actions,
    replace::{self, unique},
};
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use serde_json::json;
use std::path::{Path, PathBuf};
use tokio::{
    fs,
    io::{AsyncRead, AsyncReadExt, AsyncWriteExt},
};

const LIMIT: usize = 2 * 1024 * 1024;

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum Choice {
    Builtin,
    Notepad,
    Custom,
}

#[derive(Default)]
pub struct Document {
    path: String,
    parent: String,
    original: String,
    scratch: Option<Scratch>,
}
struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

async fn text_from(src: impl AsyncRead + Unpin) -> Result<String> {
    let mut bytes = Vec::new();
    src.take(LIMIT as u64 + 1).read_to_end(&mut bytes).await?;
    ensure!(bytes.len() <= LIMIT, "文本编辑上限为 2 MB，请下载后编辑");
    ensure!(!bytes.contains(&0), "无法编辑二进制文件");
    String::from_utf8(bytes).context("仅支持 UTF-8 文件，请下载后选择其他编码")
}
async fn load(s: Option<&SftpSession>, path: &str) -> Result<String> {
    if let Some(s) = s {
        ensure!(
            s.symlink_metadata(path).await?.is_regular(),
            "仅支持编辑普通文件"
        );
        text_from(s.open(path).await?).await
    } else {
        ensure!(
            fs::symlink_metadata(path).await?.is_file(),
            "仅支持编辑普通文件"
        );
        text_from(fs::File::open(path).await?).await
    }
}
fn editor_path() -> PathBuf {
    crate::data_dir().join("editor.json")
}
pub async fn pick(ui: &Ui) -> Result<()> {
    let Some(exe) = tokio::task::spawn_blocking(|| {
        rfd::FileDialog::new()
            .set_title("选择可信的文本编辑器程序")
            .add_filter("Windows 程序", &["exe"])
            .pick_file()
    })
    .await?
    else {
        return Ok(());
    };
    check_editor(&exe)?;
    fs::write(editor_path(), serde_json::to_vec(&exe)?).await?;
    ui.emit(
        "editorChosen",
        exe.file_name().unwrap_or_default().to_string_lossy(),
    );
    Ok(())
}
fn check_editor(path: &Path) -> Result<()> {
    ensure!(
        path.is_absolute()
            && path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
            && path.is_file(),
        "请选择本机可用的 .exe 文本编辑器"
    );
    Ok(())
}
async fn launch(choice: Choice, text: &str) -> Result<Scratch> {
    let exe = match choice {
        Choice::Notepad => {
            PathBuf::from(std::env::var_os("SystemRoot").context("Windows 目录不可用")?)
                .join(r"System32\notepad.exe")
        }
        Choice::Custom => serde_json::from_slice(
            &fs::read(editor_path())
                .await
                .context("请先选择文本编辑器")?,
        )?,
        Choice::Builtin => bail!("无需外部编辑器"),
    };
    check_editor(&exe)?;
    let root = crate::data_dir().join("edit");
    fs::create_dir_all(&root).await?;
    let path = root.join(format!("{}.txt", unique()));
    let mut file = fs::File::create_new(&path).await?;
    let scratch = Scratch(path);
    file.write_all(text.as_bytes()).await?;
    file.flush().await?;
    drop(file);
    // Only pass a locally generated text file to the user-selected editor.
    std::process::Command::new(exe)
        .arg(&scratch.0)
        .current_dir(&root)
        .spawn()
        .context("无法启动编辑器")?;
    Ok(scratch)
}

async fn store_remote(
    s: &SftpSession,
    dir: &str,
    path: &str,
    original: &str,
    text: &str,
) -> Result<()> {
    let meta = s.symlink_metadata(path).await?;
    replace::remote(s, dir, path, &meta, text.len() as u64, async |mut file| {
        file.write_all(text.as_bytes()).await?;
        file.shutdown().await?;
        ensure!(
            load(Some(s), path).await? == original,
            "原文件已变更，请保留修改并重新打开文件"
        );
        Ok(())
    })
    .await
}

impl Document {
    pub async fn open(
        &mut self,
        ui: &Ui,
        s: Option<&SftpSession>,
        parent: &str,
        name: &str,
        choice: Choice,
    ) -> Result<()> {
        let path = actions::target(parent, name, s.is_some())?;
        let original = load(s, &path).await?;
        let scratch = if choice == Choice::Builtin {
            None
        } else {
            Some(launch(choice, &original).await?)
        };
        *self = Document {
            path,
            parent: parent.to_owned(),
            original,
            scratch,
        };
        if self.scratch.is_some() {
            ui.emit("externalEdit", &self.path)
        } else {
            ui.emit("editText", json!({"path":self.path,"text":self.original}))
        }
        Ok(())
    }
    pub async fn import(&self, ui: &Ui) -> Result<()> {
        let file = &self.scratch.as_ref().context("编辑已结束")?.0;
        let text = text_from(fs::File::open(file).await?).await?;
        ui.emit("editText", json!({"path":self.path,"text":text}));
        Ok(())
    }
    pub async fn save(&mut self, s: Option<&SftpSession>, mut text: String) -> Result<String> {
        ensure!(!self.path.is_empty(), "未打开文件");
        if self.original.contains("\r\n") && !self.original.replace("\r\n", "").contains('\n') {
            text = text.replace("\r\n", "\n").replace('\n', "\r\n");
        }
        ensure!(
            text.len() <= LIMIT && !text.contains('\0'),
            "请将 UTF-8 文本控制在 2 MB 以内"
        );
        if text != self.original {
            if let Some(s) = s {
                store_remote(s, &self.parent, &self.path, &self.original, &text).await?;
            } else {
                let tmp = Path::new(&self.parent).join(unique());
                let mut out = fs::File::create_new(&tmp).await?;
                let scratch = Scratch(tmp);
                out.write_all(text.as_bytes()).await?;
                out.sync_all().await?;
                drop(out);
                ensure!(
                    load(None, &self.path).await? == self.original,
                    "原文件已变更，请保留修改并重新打开文件"
                );
                fs::rename(&scratch.0, &self.path).await?;
            }
        }
        let parent = self.parent.clone();
        *self = Self::default();
        Ok(parent)
    }
}
