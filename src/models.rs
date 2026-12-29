//! Nhận dạng đời máy và suy ra máy có những bộ phận nào. Không đoán khi không biết.
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Bộ phận theo đời máy. "Không có" thì mục kiểm là KHÔNG ÁP DỤNG, khác với CHƯA KIỂM.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Caps {
    /// Tên dòng máy theo macOS: "MacBook Air", "Mac mini", "iMac"...
    pub family: String,
    pub model_id: String,
    pub apple_silicon: bool,
    /// Chip bảo mật T2 (Mac Intel 2018-2020)
    pub t2: bool,
    /// Chip T1 (MacBook Pro Touch Bar 2016-2017)
    pub t1: bool,
    pub laptop: bool,
    pub builtin_display: bool,
    pub fans: bool,
    /// Hàng F là Touch Bar, không có phím vật lý
    pub touchbar: bool,
    pub camera: bool,
    pub mic: bool,
    /// App báo lên: cảm biến Touch ID có nhận được không
    pub touch_id: bool,
    pub tb_ports: usize,
    pub release_year: Option<i64>,
    /// Tên đời máy theo Apple, vd "MacBook Pro (14-inch, Nov 2024)"; trống = không nhận ra
    pub generation: String,
}

const TOUCH_BAR: &[&str] = &[
    "MacBookPro13,2", "MacBookPro13,3", "MacBookPro14,2", "MacBookPro14,3", "MacBookPro15,1", "MacBookPro15,2",
    "MacBookPro15,3", "MacBookPro15,4", "MacBookPro16,1", "MacBookPro16,2", "MacBookPro16,3", "MacBookPro16,4",
    "MacBookPro17,1", "Mac14,7",
];

/// Năm mở bán của máy Apple Silicon. Đời không có ở đây thì "không thể xác định",
/// nên chỉ thêm khi chắc: ghi năm muộn hơn thật sẽ gây cảnh báo sai.
const SILICON_YEARS: &[(i64, &str)] = &[
    (2020, "MacBookAir10,1 MacBookPro17,1 Macmini9,1"),
    (2021, "MacBookPro18,1 MacBookPro18,2 MacBookPro18,3 MacBookPro18,4 iMac21,1 iMac21,2"),
    (2022, "Mac13,1 Mac13,2 Mac14,2 Mac14,7"),
    (2023, "Mac14,3 Mac14,5 Mac14,6 Mac14,8 Mac14,9 Mac14,10 Mac14,12 Mac14,13 Mac14,14 Mac14,15 Mac15,3 Mac15,4 Mac15,5 Mac15,6 Mac15,7 Mac15,8 Mac15,9 Mac15,10 Mac15,11"),
    (2024, "Mac15,12 Mac15,13 Mac16,1 Mac16,2 Mac16,3 Mac16,5 Mac16,6 Mac16,7 Mac16,8 Mac16,10 Mac16,11"),
    (2025, "Mac15,14 Mac16,9 Mac16,12 Mac16,13 Mac17,2"),
];

pub fn silicon_year(id: &str) -> Option<i64> {
    SILICON_YEARS.iter().find(|(_, ids)| ids.split(' ').any(|x| x == id)).map(|(y, _)| *y)
}

/// Năm ghi trong tên thương mại Apple, vd "... (Mid 2018)".
pub fn year_in_name(name: &str) -> Option<i64> {
    let tail = name.rsplit_once('(')?.1;
    tail.split(|c: char| !c.is_ascii_digit()).filter_map(|w| w.parse().ok()).find(|y| (2006..2100).contains(y))
}

/// Tên đời máy macOS tự biết (chỉ đọc): Apple Silicon ghi trong cây thiết bị,
/// Mac Intel tra bảng tên có sẵn trong hệ thống. Không có thì là "không nhận ra".
pub fn marketing_name(model_id: &str, apple_silicon: bool) -> Option<String> {
    if apple_silicon {
        let out = crate::sys::stdout("/usr/sbin/ioreg", &["-r", "-k", "product-name"], 10)?;
        return product_name(&out);
    }
    let path = "/System/Library/PrivateFrameworks/ServerInformation.framework/Versions/A/Resources/en.lproj/SIMachineAttributes.plist";
    let v = plist::Value::from_file(path).ok()?;
    let name = v.as_dictionary()?.get(model_id)?.as_dictionary()?.get("_LOCALIZABLE_")?.as_dictionary()?.get("marketingModel")?.as_string()?;
    Some(name.to_string())
}

/// Dòng `"product-name" = <"MacBook Pro (14-inch, Nov 2024)">`.
fn product_name(ioreg: &str) -> Option<String> {
    let line = ioreg.lines().find(|l| l.contains("\"product-name\""))?;
    let name = line.split("<\"").nth(1)?.split("\">").next()?.trim_end_matches('\0');
    (!name.is_empty()).then(|| name.to_string())
}

pub struct Detected<'a> {
    pub hardware: Option<&'a Value>,
    pub ibridge: Option<&'a Value>,
    pub touch_id: bool,
    pub tb_ports: usize,
    pub generation: Option<String>,
}

pub fn caps(d: &Detected) -> Caps {
    let get = |k: &str| d.hardware.and_then(|h| h[k].as_str()).unwrap_or_default();
    // "Mac" trơ trọi: macOS không biết dòng máy, coi như chưa nhận ra (không loại bỏ bộ phận nào).
    let family = Some(get("machine_name")).filter(|n| *n != "Mac").unwrap_or_default().to_string();
    let model_id = get("machine_model").to_string();
    let apple_silicon = get("chip_type").starts_with("Apple");
    let bridge = d.ibridge.and_then(|b| b["ibridge_model_name"].as_str()).unwrap_or_default();
    let t2 = !apple_silicon && bridge.contains("T2");
    let t1 = !apple_silicon && bridge.contains("T1");
    let laptop = family.starts_with("MacBook");
    let imac = family.starts_with("iMac");
    let fans = !family.is_empty() && !(family == "MacBook" || family == "MacBook Neo" || (family == "MacBook Air" && apple_silicon));
    Caps {
        touchbar: TOUCH_BAR.contains(&model_id.as_str()),
        // Ưu tiên năm trong tên máy tự khai; bảng dựng sẵn chỉ dự phòng.
        release_year: d.generation.as_deref().and_then(year_in_name).or_else(|| silicon_year(&model_id).filter(|_| apple_silicon)),
        generation: d.generation.clone().unwrap_or_default(),
        builtin_display: laptop || imac,
        camera: laptop || imac,
        mic: laptop || imac,
        touch_id: d.touch_id,
        tb_ports: d.tb_ports,
        family,
        model_id,
        apple_silicon,
        t2,
        t1,
        laptop,
        fans,
    }
}

impl Caps {
    /// Có chip bảo mật (Activation Lock, Secure Boot, Xóa tất cả nội dung).
    pub fn secure_chip(&self) -> bool {
        self.apple_silicon || self.t2
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use serde_json::json;

    pub fn of(name: &str, id: &str, chip: Option<&str>, bridge: Option<&str>) -> Caps {
        let mut hw = json!({"machine_name": name, "machine_model": id});
        if let Some(c) = chip {
            hw["chip_type"] = json!(c);
        }
        let ib = bridge.map(|b| json!({"ibridge_model_name": b}));
        caps(&Detected { hardware: Some(&hw), ibridge: ib.as_ref(), touch_id: false, tb_ports: 2, generation: None })
    }

    #[test]
    fn families() {
        let air = of("MacBook Air", "Mac15,12", Some("Apple M3"), None);
        assert!(air.laptop && !air.fans && air.camera && air.secure_chip() && air.release_year == Some(2024));
        let studio = of("Mac Studio", "Mac13,1", Some("Apple M1 Max"), None);
        assert!(!studio.laptop && studio.fans && !studio.camera && !studio.builtin_display);
        let t2 = of("MacBook Pro", "MacBookPro15,2", None, Some("Apple T2 Security Chip"));
        assert!(t2.t2 && t2.touchbar && t2.fans && t2.secure_chip());
        for (id, chip) in [("Mac14,8", Some("Apple M2 Ultra")), ("MacPro7,1", None)] {
            let pro = of("Mac Pro", id, chip, None);
            assert!(!pro.laptop && pro.fans && !pro.camera && !pro.mic && !pro.builtin_display, "{id}");
        }
        let neo = of("MacBook Neo", "Mac17,5", Some("Apple A18 Pro"), None);
        assert!(neo.laptop && !neo.fans && neo.camera && neo.apple_silicon);
        let old = of("MacBook Air", "MacBookAir7,2", None, None);
        assert!(old.fans && !old.secure_chip() && !old.apple_silicon);
        assert_eq!(of("MacBook Air", "Mac99,1", Some("Apple M9"), None).release_year, None);
        assert!(of("Mac", "Mac99,9", None, None).family.is_empty());
        assert_eq!(year_in_name("13\" MacBook Pro (Mid 2018)"), Some(2018));
        assert_eq!(year_in_name("MacBook Air (Original)"), None);
        assert_eq!(year_in_name("MacBook Pro (14-inch, Nov 2024)"), Some(2024));
        assert_eq!(product_name("  |   \"product-name\" = <\"Mac mini (2024)\">").as_deref(), Some("Mac mini (2024)"));
    }
}
