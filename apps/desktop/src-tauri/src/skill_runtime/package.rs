//! 只解析固定声明。正文仅识别专用工作流，说明和参考资料不进入任务参数，不能扩展工具或下载依赖。
use std::collections::BTreeMap;

use base64::{Engine, engine::general_purpose::STANDARD};

use super::{ResolvedSkill, TrialSkill, WorkflowStep, workflow};
use crate::{
    crypto::sha256_hex,
    skillpack::{self, EntryKind, MAX_TEMPLATE_BYTES, PackEntry},
};

pub(super) const MAX_UPLOAD: usize = 16 * 1024 * 1024;
const MAX_MANIFEST: usize = 64 * 1024;
pub(super) const KINDS: [&str; 3] = ["weekly", "recon", "minutes"];

pub(super) fn decode(payload: &str) -> Result<Vec<u8>, String> {
    if payload.len() > MAX_UPLOAD.div_ceil(3) * 4 {
        return Err("导入文件不能超过 16 MiB".into());
    }
    let raw = STANDARD
        .decode(payload)
        .map_err(|_| "技能文件读取失败，请重新选择")?;
    if raw.is_empty() || raw.len() > MAX_UPLOAD {
        return Err("请选择非空且不超过 16 MiB 的技能文件".into());
    }
    Ok(raw)
}

pub(super) fn entries(filename: &str, bytes: &[u8]) -> Result<(Vec<PackEntry>, bool), String> {
    skillpack::portable_segment(filename)?;
    if bytes.is_empty() || bytes.len() > MAX_UPLOAD {
        return Err("请选择非空且不超过 16 MiB 的技能文件".into());
    }
    if filename.eq_ignore_ascii_case("SKILL.md") {
        return Ok((
            vec![PackEntry {
                path: "SKILL.md".into(),
                kind: EntryKind::File(bytes.into()),
            }],
            false,
        ));
    }
    if !filename.to_ascii_lowercase().ends_with(".zip") {
        return Err("需适配，请导入 ZIP 或独立的 SKILL.md".into());
    }
    let mut files =
        skillpack::extract_zip_entries(bytes, MAX_TEMPLATE_BYTES).map_err(|e| e.to_string())?;
    // 支持 Finder / Explorer 将整个目录压成一个 ZIP。解开最多一层前缀。
    if !files.iter().any(|entry| entry.path == "SKILL.md") {
        let folder = files
            .first()
            .and_then(|item| item.path.split_once('/'))
            .map(|(name, _)| format!("{name}/"))
            .ok_or("缺少根目录 SKILL.md")?;
        for item in &mut files {
            item.path = item
                .path
                .strip_prefix(&folder)
                .ok_or("ZIP 必须只含一个技能目录")?
                .into();
        }
    }
    Ok((files, true))
}

pub(super) const BLOCKED_TEXT: &[&str] = &[
    "http:",
    "https:",
    "ftp:",
    "file:",
    "javascript:",
    "data:",
    "<script",
    "<iframe",
    "<img",
    "<object",
    "<embed",
    "<svg",
    "<link",
    "<style",
    "url(//",
    "](//",
    "://",
];

pub(super) fn safe_text(text: &str) -> Result<(), String> {
    if text.chars().any(|c| {
        (c.is_control() && !matches!(c, '\t' | '\r' | '\n'))
            || matches!(c, '\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
    }) {
        return Err("禁止控制字符或隐藏文字方向".into());
    }
    let lower = text.to_ascii_lowercase();
    if BLOCKED_TEXT.iter().any(|s| lower.contains(s)) {
        return Err("禁止联网、活动内容和外部资源，请改用包内纯文本".into());
    }
    Ok(())
}

fn read_text(item: &PackEntry) -> Result<&str, String> {
    let EntryKind::File(bytes) = &item.kind else {
        return Err("禁止包内链接".into());
    };
    let text =
        std::str::from_utf8(bytes).map_err(|_| format!("需适配，{} 不是 UTF-8 文本", item.path))?;
    safe_text(text)?;
    Ok(text)
}

fn valid_project(value: &str) -> bool {
    super::workflow::single_line(value, 80)
        && !value.is_empty()
        && !value.contains("  ")
        && !value.chars().any(|c| {
            (c.is_whitespace() && c != ' ')
                || matches!(c, '*' | '?' | '[' | ']' | '＊' | '？' | '［' | '］')
                || skillpack::hidden_mark(c)
        })
}

fn frontmatter(text: &str) -> Result<BTreeMap<&str, &str>, String> {
    let mut lines = text.lines();
    if lines.next() != Some("---") {
        return Err("需适配，SKILL.md 顶部应有以 --- 包围的声明".into());
    }
    let mut fields = BTreeMap::new();
    for line in lines {
        if line.trim() == "---" {
            return Ok(fields);
        }
        if line.trim().is_empty() {
            continue;
        }
        let (key, value) = line
            .split_once(':')
            .ok_or("需适配，请按每行一个字段填写声明")?;
        let key = key.trim();
        let raw = value.trim();
        let value = raw
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .unwrap_or(raw);
        if key == "project" && !valid_project(value) {
            return Err("项目需为 1 至 80 字的准确名称，不能包含空白混淆或通配符".into());
        }
        let value = value.trim();
        match key {
            "name" | "description" | "id" | "version" | "kind" | "source" | "license"
            | "requires" | "template" | "master" | "note" | "title" | "project" => {}
            "tools" | "allowed-tools" | "scripts" | "script" | "command" | "shell" | "url"
            | "network" | "hooks" | "permissions" => {
                return Err(format!("禁止声明 {key}，只可使用本机内置的办公动作"));
            }
            _ => {
                return Err(format!(
                    "需适配，无法识别声明字段 {}",
                    key.chars().take(40).collect::<String>()
                ));
            }
        }
        let limit = match key {
            "name" | "id" => 64,
            "title" => 80,
            "note" => 500,
            _ => 240,
        };
        if value.is_empty() || value.chars().count() > limit {
            return Err(format!("需适配，{key} 需填写 1 至 {limit} 个字符"));
        }
        if fields.insert(key, value).is_some() {
            return Err(format!("重复声明 {key}"));
        }
    }
    Err("需适配，缺少声明结束行 ---".into())
}

fn supported_resource(item: &PackEntry) -> Result<(), String> {
    let name = &item.path;
    if name.len() > 512 {
        return Err("资源路径过长".into());
    }
    let Some((dir, _)) = name.split_once('/') else {
        return Err(format!("禁止未知文件 {name}"));
    };
    if !matches!(dir, "references" | "assets" | "templates") {
        return Err(format!("禁止脚本或未批准的目录 {name}"));
    }
    let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    if !matches!(ext.as_str(), "txt" | "md") {
        return Err(format!(
            "禁止可执行文件或未批准的资源 {name}，试用版仅接受 .txt 和 .md"
        ));
    }
    read_text(item)?;
    Ok(())
}

/// 母版是纯文本版式数据。只提取页号、标题和说明，参考正文不进入执行计划。
fn append_master(
    entry: &PackEntry,
    steps: &mut Vec<WorkflowStep>,
    title: &str,
    note: &str,
) -> Result<(), String> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Master {
        format: String,
        pages: Vec<Page>,
        #[serde(default)]
        reference: String,
    }
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Page {
        page: usize,
        title: String,
        note: String,
    }
    let EntryKind::File(bytes) = &entry.kind else {
        return Err("禁止母版链接".into());
    };
    let master: Master = serde_json::from_slice(bytes)
        .map_err(|_| "母版不是有效的周报纯文本格式，禁止二进制、未知参数或指令")?;
    if master.format != "ronghe-weekly-v1" || !(1..=6).contains(&master.pages.len()) {
        return Err("周报母版需声明 ronghe-weekly-v1 和 1 至 6 个页面".into());
    }
    safe_text(&master.reference)?;
    for page in master.pages {
        if page.page == 1
            && ((!title.is_empty() && !page.title.is_empty())
                || (!note.is_empty() && !page.note.is_empty()))
        {
            return Err("母版封面与技能声明重复填写标题或备注".into());
        }
        steps.push(WorkflowStep::SetSlide {
            page: page.page,
            title: page.title,
            note: page.note,
        });
    }
    workflow::validate_steps(steps, "weekly")
}

fn valid_version(value: &str) -> bool {
    value.split('.').count() == 3
        && value.split('.').all(|part| {
            part.bytes().all(|c| c.is_ascii_digit())
                && part.parse::<u32>().is_ok()
                && (part == "0" || !part.starts_with('0'))
        })
}

pub(super) fn parse(source: &str, filename: &str, bytes: &[u8]) -> Result<TrialSkill, String> {
    let (entries, is_zip) = entries(filename, bytes)?;
    let manifest = entries
        .iter()
        .find(|e| e.path == "SKILL.md")
        .ok_or("缺少 SKILL.md")?;
    if !matches!(&manifest.kind, EntryKind::File(b) if b.len()<=MAX_MANIFEST) {
        return Err("SKILL.md 不得超过 64 KiB".into());
    }
    let text = read_text(manifest)?;
    let fields = frontmatter(text)?;
    let plan = skillpack::validate(&entries, MAX_TEMPLATE_BYTES).map_err(|e| e.to_string())?;
    let field = |key: &str| fields.get(key).copied().unwrap_or_default();
    if field("name") != plan.name
        || field("version") != plan.version
        || !valid_version(&plan.version)
    {
        return Err("需适配，声明中须含 name 和三段数字版本 version，例如 1.0.0".into());
    }
    if fields.contains_key("source") && field("source") != source {
        return Err("来源不符，个人导入不能声明内置或企业身份".into());
    }
    if source != "personal" && fields.contains_key("project") {
        return Err("项目范围只允许个人技能声明".into());
    }
    let kind = field("kind");
    if !KINDS.contains(&kind) {
        return Err("需适配，kind 仅支持 weekly、recon 和 minutes".into());
    }
    let id = field("id");
    if !id.is_empty()
        && !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return Err("需适配，id 只允许英文字母、数字、下划线与短横线".into());
    }
    let skill_id = match source {
        "personal" => {
            let key = if id.is_empty() {
                format!("name:{}", plan.name)
            } else {
                format!("id:{id}")
            };
            format!("personal-{}", &sha256_hex(key.as_bytes())[..32])
        }
        "enterprise" if field("source") == "enterprise" && id == format!("s-{kind}") => {
            id.to_owned()
        }
        _ => return Err("来源或技能标识不符合授权".into()),
    };
    if !skillpack::valid_rights_field(field("license"))
        || !workflow::single_line(field("license"), 240)
    {
        return Err(
            "需适配，请在 license 中填写明确的自用许可或企业授权，不能使用待确认等占位内容".into(),
        );
    }
    if !matches!(field("requires"), "" | "office") {
        return Err(format!(
            "缺少依赖 {}，不自动下载或执行外部程序",
            field("requires")
        ));
    }
    let template = field("template");
    let master = field("master");
    if !master.is_empty()
        && (source != "personal"
            || kind != "weekly"
            || master == template
            || !master.starts_with("templates/")
            || !master.ends_with(".master.txt")
            || !plan.resource_rights.iter().any(|r| r.path == master))
    {
        return Err("母版仅限个人周报使用，请核对母版格式及资源许可".into());
    }
    for rights in &plan.resource_rights {
        for value in [
            &rights.path,
            &rights.owner,
            &rights.license,
            &rights.evidence,
        ] {
            if !workflow::single_line(value, 512) {
                return Err("资源授权字段禁止链接、控制字符或隐藏方向".into());
            }
        }
    }
    for entry in entries.iter().filter(|e| {
        e.path != "SKILL.md" && e.path != skillpack::RESOURCE_MANIFEST && e.path != master
    }) {
        supported_resource(entry)?;
        // 旧包只兼容已明确引用的小备注及普通参考说明。素材和其他模板需逐件核对。
        if plan.resource_rights.is_empty()
            && (!(entry.path == template || entry.path.starts_with("references/"))
                || !matches!(&entry.kind,EntryKind::File(bytes) if bytes.len() <= MAX_MANIFEST))
        {
            return Err("请为附加模板、素材或大文件提供资源许可清单 resources.json".into());
        }
    }
    let note = if template.is_empty() {
        field("note")
    } else {
        if !template.starts_with("templates/") || !field("note").is_empty() {
            return Err(
                "需适配，template 必须指向 templates/ 内的文本，且不能同时声明 note".into(),
            );
        }
        let entry = entries
            .iter()
            .find(|e| e.path == template)
            .ok_or("缺少声明中的备注模板")?;
        let text = read_text(entry)?.trim();
        if text.is_empty() || text.chars().count() > 500 {
            return Err("备注模板需包含 1 至 500 个字符".into());
        }
        text
    };
    if kind == "weekly"
        && (!super::workflow::single_line(field("title"), 24)
            || !super::workflow::single_line(note, 64))
    {
        return Err("需适配，周报封面标题最多 24 字，备注最多 64 字，均须使用单行文字".into());
    }
    let mut steps = workflow::parse(text, kind)?;
    if !master.is_empty() {
        let entry = entries
            .iter()
            .find(|e| e.path == master)
            .ok_or("缺少母版")?;
        append_master(entry, &mut steps, field("title"), note)?;
    }
    Ok(TrialSkill {
        workflow: steps,
        master: master.into(),
        resource_rights: plan.resource_rights,
        skill: ResolvedSkill {
            skill_id,
            name: plan.name,
            version: plan.version,
            digest: plan.digest,
            kind: kind.into(),
            title: field("title").into(),
            note: note.into(),
            project: field("project").into(),
            activation_id: String::new(),
        },
        source: source.into(),
        description: field("description").into(),
        license: field("license").into(),
        files: plan.files,
        is_zip,
        state: "installed".into(),
        mandatory: false,
        pinned: false,
        receipt: None,
        reason: String::new(),
        pending: None,
        proof: None,
    })
}
