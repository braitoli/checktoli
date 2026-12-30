//! Kết quả kiểm tra và quy tắc kết luận mua / thương lượng / không mua.
use crate::i18n::t;
use crate::{k, tr};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Pass,
    Warn,
    Fail,
    NotChecked,
    /// Số liệu tham khảo, không chấm đạt hay lỗi.
    Info,
    /// Không áp dụng cho loại máy này (vd pin trên Mac mini).
    Na,
}

impl Status {
    pub fn label(self) -> String {
        t(match self {
            Status::Pass => k!("PASS"),
            Status::Warn => k!("WARNING"),
            Status::Fail => k!("FAIL"),
            Status::NotChecked => k!("NOT CHECKED"),
            Status::Info => k!("FOR INFO"),
            Status::Na => k!("NOT APPLICABLE"),
        })
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Item {
    pub id: String,
    pub group: String,
    pub title: String,
    pub status: Status,
    pub value: String,
    pub note: String,
    /// Mục bắt buộc: còn "chưa kiểm" thì không được kết luận MUA.
    pub critical: bool,
    /// Carried over from an earlier run.
    #[serde(default)]
    pub old: bool,
    /// Value seen by the earlier run when this run reads a different one.
    #[serde(default)]
    pub prev: String,
}

pub fn item(group: impl Into<String>, id: &str, title: impl Into<String>, status: Status, value: impl Into<String>, note: impl Into<String>) -> Item {
    Item {
        id: id.into(),
        group: group.into(),
        title: title.into(),
        status,
        value: value.into(),
        note: note.into(),
        critical: false,
        old: false,
        prev: String::new(),
    }
}

impl Item {
    pub fn crit(mut self) -> Self {
        self.critical = true;
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Verdict {
    DoNotBuy,
    Negotiate,
    Incomplete,
    Buy,
}

impl Verdict {
    pub fn label(self) -> String {
        t(match self {
            Verdict::DoNotBuy => k!("DO NOT BUY"),
            Verdict::Negotiate => k!("NEGOTIATE"),
            Verdict::Incomplete => k!("NOT ENOUGH DATA TO DECIDE"),
            Verdict::Buy => k!("OK TO BUY"),
        })
    }

    /// Chữ kết luận theo mục đích: mua máy cũ hay nghiệm thu máy mới.
    pub fn label_for(self, new_mac: bool) -> String {
        match self {
            Verdict::DoNotBuy if new_mac => t("DO NOT ACCEPT"),
            Verdict::Negotiate if new_mac => t("CHECK WITH THE STORE"),
            Verdict::Buy if new_mac => t("ACCEPT THE MAC"),
            v => v.label(),
        }
    }
}

/// LỖI bất kỳ → không mua. Còn mục bắt buộc chưa kiểm → chưa đủ dữ liệu
/// (cảnh báo không được che mục chưa kiểm). Sau đó mới tới thương lượng và mua.
pub fn verdict(items: &[Item]) -> (Verdict, Vec<String>) {
    let pick = |f: &dyn Fn(&Item) -> bool| -> Vec<String> {
        items
            .iter()
            // The preliminary MDM result only sums up other items.
            .filter(|i| i.id != "mdm_prelim" && f(i))
            .map(|i| if i.value.is_empty() { i.title.clone() } else { format!("{}: {}", i.title, i.value) })
            .collect()
    };
    let fails = pick(&|i| i.status == Status::Fail);
    let warns = pick(&|i| i.status == Status::Warn);
    let missing = pick(&|i| i.critical && i.status == Status::NotChecked);
    let tag = |p: &str, v: Vec<String>| v.into_iter().map(|s| format!("[{}] {s}", t(p))).collect::<Vec<_>>();
    let v = if !fails.is_empty() {
        Verdict::DoNotBuy
    } else if !missing.is_empty() {
        Verdict::Incomplete
    } else if !warns.is_empty() {
        Verdict::Negotiate
    } else {
        Verdict::Buy
    };
    let mut reasons = tag(k!("FAIL"), fails);
    reasons.extend(tag(k!("WARNING"), warns));
    reasons.extend(tag(k!("NOT CHECKED, REQUIRED"), missing));
    if v == Verdict::Buy {
        reasons.push(t("No faults or warnings in the items checked."));
        let rest = items.iter().filter(|i| i.status == Status::NotChecked).map(|i| i.title.clone()).collect();
        reasons.extend(tag(k!("STILL NOT CHECKED"), rest));
    }
    (v, reasons)
}

/// The reasons as shown on screen and in the PDF: unchecked items share one line each.
pub fn summary(items: &[Item]) -> (Verdict, Vec<String>) {
    let (v, mut reasons) = verdict(items);
    let unchecked = |critical: bool| -> Vec<&str> {
        items.iter().filter(|i| i.status == Status::NotChecked && i.critical == critical).map(|i| i.title.as_str()).collect()
    };
    let required = unchecked(true);
    if !required.is_empty() {
        reasons.truncate(reasons.len() - required.len());
        reasons.push(tr!("Required items still not checked ({0}): {1}", required.len(), required.join("; ")));
    }
    if v == Verdict::Buy {
        let rest = unchecked(false);
        if !rest.is_empty() {
            reasons.truncate(reasons.len() - rest.len());
            reasons.push(tr!("Other items still not checked ({0}): {1}", rest.len(), rest.join("; ")));
        }
    }
    (v, reasons)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn it(s: Status, critical: bool) -> Item {
        let mut i = item("g", "x", "t", s, "v", "");
        i.critical = critical;
        i
    }

    #[test]
    fn verdict_rules() {
        assert_eq!(verdict(&[it(Status::Pass, true)]).0, Verdict::Buy);
        assert_eq!(verdict(&[it(Status::NotChecked, true)]).0, Verdict::Incomplete);
        assert_eq!(verdict(&[it(Status::NotChecked, false)]).0, Verdict::Buy);
        assert_eq!(verdict(&[it(Status::Warn, false), it(Status::NotChecked, true)]).0, Verdict::Incomplete);
        assert_eq!(verdict(&[it(Status::Warn, false), it(Status::Pass, true)]).0, Verdict::Negotiate);
        assert!(verdict(&[it(Status::NotChecked, false)]).1.iter().any(|r| r.contains("STILL NOT CHECKED")));
        assert_eq!(verdict(&[it(Status::Warn, false), it(Status::Fail, false)]).0, Verdict::DoNotBuy);
        assert_eq!(verdict(&[it(Status::Na, true)]).0, Verdict::Buy);
    }
}
