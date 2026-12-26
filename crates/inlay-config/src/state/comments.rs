//! 审阅批注独立于被审阅内容保存。缺少上下文的旧批注保留为文件级待办。
use super::{Json, PathBuf};

/// 审阅意见的处理状态。
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum ReviewState {
    /// 待修改。
    #[default]
    Fix,
    /// 疑问。
    Question,
    /// 建议。
    Suggestion,
    /// 已解决。
    Resolved,
}

/// 一条审阅意见。路径相对仓库根目录；不存储代码片段。
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ReviewComment {
    /// 相对路径。
    pub path: PathBuf,
    /// 单独的未暂存部分（部分暂存时）。
    pub unstaged: bool,
    /// 位于旧版本。
    pub old: bool,
    /// 起始行，0 表示整个文件。
    pub first: usize,
    /// 最后一行，含本行。
    pub last: usize,
    /// 意见所属版本的内容摘要。
    pub version: String,
    /// 差异的提交号，未提交时为基准提交。
    pub commit: String,
    /// 反馈类型。
    pub state: ReviewState,
    /// 用户的意见。
    pub text: String,
}

impl ReviewComment {
    /// 每份审阅最多保留的批注数。
    pub const LIMIT: usize = 512;

    pub(super) fn json(&self) -> Json {
        Json::object(vec![
            (
                "path",
                Json::String(self.path.to_string_lossy().into_owned()),
            ),
            ("old", Json::Bool(self.old)),
            ("unstaged", Json::Bool(self.unstaged)),
            ("first", Json::Number(self.first as f64)),
            ("last", Json::Number(self.last as f64)),
            ("version", Json::String(self.version.clone())),
            ("commit", Json::String(self.commit.clone())),
            (
                "state",
                Json::String(
                    match self.state {
                        ReviewState::Fix => "fix",
                        ReviewState::Question => "question",
                        ReviewState::Suggestion => "suggestion",
                        ReviewState::Resolved => "resolved",
                    }
                    .to_owned(),
                ),
            ),
            ("text", Json::String(self.text.clone())),
        ])
    }

    pub(super) fn read(item: &Json) -> Option<Self> {
        let values = item.as_object()?;
        let get = |key: &str| values.get(key)?.as_str();
        let path = PathBuf::from(get("path")?);
        if path.as_os_str().is_empty()
            || path
                .components()
                .any(|c| !matches!(c, std::path::Component::Normal(_)))
        {
            return None;
        }
        let number = |k: &str| {
            let n = values.get(k)?.as_number()?;
            (n.fract() == 0. && (0.0..=f64::from(u32::MAX)).contains(&n)).then_some(n as usize)
        };
        let (first, last) = (number("first")?, number("last")?);
        if last < first || (first == 0 && last != 0) {
            return None;
        }
        Some(Self {
            path,
            first,
            last,
            old: values.get("old")?.as_bool()?,
            unstaged: values.get("unstaged")?.as_bool()?,
            version: get("version")?.to_owned(),
            commit: get("commit")?.to_owned(),
            text: get("text")?.to_owned(),
            state: match get("state")? {
                "question" => ReviewState::Question,
                "suggestion" => ReviewState::Suggestion,
                "resolved" => ReviewState::Resolved,
                _ => ReviewState::Fix,
            },
        })
    }
}
