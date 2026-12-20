mod library;

use anyhow::{Context, Result, ensure};
use library::Library;
use mlua::{ChunkMode, Function, HookTriggers, Lua, LuaOptions, StdLib, Table, Value};
use std::path::Path;
use tokio::{fs::File, io::AsyncReadExt};

const SCRIPT_LIMIT: u64 = 256 * 1024;
const MAX_TAGS: usize = 32;

pub(super) struct TagScript {
    lua: Lua,
    hook: Function,
    library: Library,
}

#[derive(serde::Serialize)]
pub(super) struct Tag {
    pub namespace: String,
    pub name: String,
    pub key: String,
    pub image: Option<String>,
}

impl TagScript {
    pub(super) async fn load(path: &Path, root: &Path) -> Result<Self> {
        ensure!(
            path.is_absolute(),
            "GALLERY_TAG_SCRIPT must be an absolute path"
        );
        let mut source = Vec::new();
        File::open(path)
            .await
            .with_context(|| format!("Could not open Lua tag script {}", path.display()))?
            .take(SCRIPT_LIMIT + 1)
            .read_to_end(&mut source)
            .await?;
        ensure!(
            source.len() as u64 <= SCRIPT_LIMIT,
            "Lua tag script exceeds 256 KiB"
        );
        let library = Library::open(root)
            .await
            .context("Could not open the media library for Lua")?;
        Self::compile(&source, library).await
    }

    async fn compile(source: &[u8], library: Library) -> Result<Self> {
        let lua = Lua::new_with(
            StdLib::STRING | StdLib::TABLE | StdLib::MATH | StdLib::UTF8,
            LuaOptions::default(),
        )?;
        lua.set_memory_limit(8 * 1024 * 1024)?;
        for name in [
            "dofile",
            "loadfile",
            "load",
            "pcall",
            "xpcall",
            "collectgarbage",
            "print",
            "warn",
        ] {
            lua.globals().set(name, Value::Nil)?;
        }
        library.register(&lua)?;
        Self::limit_instructions(&lua)?;
        let exports: Table = lua
            .load(source)
            .set_name("gallery-tag-script")
            .set_mode(ChunkMode::Text)
            .eval_async()
            .await
            .context("Could not load Lua tag script")?;
        ensure!(
            matches!(exports.raw_get::<Value>("api_version")?, Value::Integer(1)),
            "Unsupported Lua tag API version"
        );
        let hook = exports
            .raw_get::<Function>("tags_for_media")
            .context("Lua tag script must export tags_for_media")?;
        Ok(Self { lua, hook, library })
    }

    pub(super) async fn cover_image(&self, path: String) -> Result<Vec<u8>> {
        let bytes = self.library.cover_bytes(path).await?;
        ensure!(
            crate::tag_media::valid_cover_jpeg(&bytes),
            "A cover outside the catalog must be a JPEG up to 1 MiB"
        );
        Ok(bytes)
    }

    fn limit_instructions(lua: &Lua) -> mlua::Result<()> {
        lua.set_global_hook(
            HookTriggers::new().every_nth_instruction(100_000),
            |_, _| {
                Err(mlua::Error::RuntimeError(
                    "Lua tag script exceeded its instruction limit".into(),
                ))
            },
        )
    }

    pub(super) async fn tags(&self, path: &str, name: &str, kind: &str) -> Result<Vec<Tag>> {
        let media = self.lua.create_table()?;
        media.set("path", path)?;
        media.set("name", name)?;
        media.set("kind", kind)?;
        self.library.reset_budget();
        Self::limit_instructions(&self.lua)?;
        let values = self
            .hook
            .call_async::<Table>(media)
            .await
            .context("Lua tags_for_media failed")?;
        let length = values.raw_len();
        ensure!(
            length <= MAX_TAGS,
            "Lua tag script returned more than 32 tags"
        );
        let mut tags = Vec::with_capacity(length);
        for entry in values.pairs::<Value, Value>() {
            let (index, value) = entry?;
            ensure!(
                matches!(index, Value::Integer(i) if i > 0 && i <= length as i64),
                "Lua tags must be a dense array"
            );
            let (value, image) = match value {
                Value::String(value) => (value, None),
                Value::Table(spec) => {
                    let name = spec
                        .raw_get::<mlua::String>("name")
                        .context("Lua tag descriptor requires a name")?;
                    let image = spec
                        .raw_get::<Option<String>>("image")
                        .context("Lua tag image must be a relative path")?;
                    if let Some(path) = &image {
                        library::validate_file_path(path)?;
                    }
                    (name, image)
                }
                _ => anyhow::bail!("Lua tags must be strings or descriptors"),
            };
            let value = value.to_str()?;
            let (namespace, name) = crate::catalog::tag_parts(value.as_ref())
                .context("Lua script returned an invalid tag name")?;
            tags.push(Tag {
                namespace,
                name: name.into(),
                key: format!("name:{}", name.to_lowercase()),
                image,
            });
        }
        ensure!(tags.len() == length, "Lua tags must be a dense array");
        Ok(tags)
    }
}
