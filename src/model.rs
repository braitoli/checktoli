//! Kết quả kiểm tra và quy tắc kết luận mua / thương lượng / không mua.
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
    pub fn label(self) -> &'static str {
        match self {
            Status::Pass => "ĐẠT",
            Status::Warn => "CẢNH BÁO",
            Status::Fail => "LỖI",
            Status::NotChecked => "CHƯA KIỂM",
            Status::Info => "THÔNG TIN",
            Status::Na => "KHÔNG ÁP DỤNG",
        }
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
}

pub fn item(group: &str, id: &str, title: &str, status: Status, value: impl Into<String>, note: impl Into<String>) -> Item {
    Item {
        id: id.into(),
        group: group.into(),
        title: title.into(),
        status,
        value: value.into(),
        note: note.into(),
        critical: false,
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
    pub fn label(self) -> &'static str {
        match self {
            Verdict::DoNotBuy => "KHÔNG MUA",
            Verdict::Negotiate => "THƯƠNG LƯỢNG",
            Verdict::Incomplete => "CHƯA ĐỦ DỮ LIỆU ĐỂ KẾT LUẬN",
            Verdict::Buy => "MUA ĐƯỢC",
        }
    }

    /// Chữ kết luận theo mục đích: mua máy cũ hay nghiệm thu máy mới.
    pub fn label_for(self, new_mac: bool) -> &'static str {
        match self {
            Verdict::DoNotBuy if new_mac => "KHÔNG NHẬN MÁY",
            Verdict::Negotiate if new_mac => "HỎI LẠI NƠI BÁN",
            Verdict::Buy if new_mac => "NHẬN MÁY",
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
            .filter(|i| f(i))
            .map(|i| if i.value.is_empty() { i.title.clone() } else { format!("{}: {}", i.title, i.value) })
            .collect()
    };
    let fails = pick(&|i| i.status == Status::Fail);
    let warns = pick(&|i| i.status == Status::Warn);
    let missing = pick(&|i| i.critical && i.status == Status::NotChecked);
    let tag = |p: &str, v: Vec<String>| v.into_iter().map(move |s| format!("{p} {s}")).collect::<Vec<_>>();
    let v = if !fails.is_empty() {
        Verdict::DoNotBuy
    } else if !missing.is_empty() {
        Verdict::Incomplete
    } else if !warns.is_empty() {
        Verdict::Negotiate
    } else {
        Verdict::Buy
    };
    let mut reasons = tag("[LỖI]", fails);
    reasons.extend(tag("[CẢNH BÁO]", warns));
    reasons.extend(tag("[CHƯA KIỂM – BẮT BUỘC]", missing));
    if v == Verdict::Buy {
        reasons.push("Không có lỗi hay cảnh báo ở các mục đã kiểm.".into());
        let rest = items.iter().filter(|i| i.status == Status::NotChecked).map(|i| i.title.clone()).collect();
        reasons.extend(tag("[CÒN CHƯA KIỂM]", rest));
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
        assert!(verdict(&[it(Status::NotChecked, false)]).1.iter().any(|r| r.contains("CÒN CHƯA KIỂM")));
        assert_eq!(verdict(&[it(Status::Warn, false), it(Status::Fail, false)]).0, Verdict::DoNotBuy);
        assert_eq!(verdict(&[it(Status::Na, true)]).0, Verdict::Buy);
    }
}
