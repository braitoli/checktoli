//! Temporary end-to-end driver: each stdin line is "path json"; "wait" blocks until the install run ends.
use std::io::BufRead;
fn main() {
    let app = checktoli::core::App::new(std::env::temp_dir().join("kt-drive"));
    let mut pack = String::from("marketing-ai");
    for line in std::io::stdin().lock().lines().map_while(Result::ok) {
        if line == "wait" {
            loop {
                std::thread::sleep(std::time::Duration::from_secs(2));
                let s = app.handle("tools", serde_json::json!({"pack": pack}));
                if s["busy"] == false {
                    for t in s["tools"].as_array().unwrap() {
                        if !t["phase"].is_null() {
                            println!("RESULT {} state={} onPath={} phase={} {}", t["id"], t["state"], t["onPath"], t["phase"], t["message"]);
                        }
                    }
                    break;
                }
            }
            continue;
        }
        let (path, body) = line.split_once(' ').unwrap_or((&line, "{}"));
        let mut body: serde_json::Value = serde_json::from_str(body).unwrap();
        if body["pack"].is_null() {
            body["pack"] = pack.clone().into();
        }
        pack = body["pack"].as_str().unwrap().into();
        let mut reply = app.handle(path, body);
        if let Some(o) = reply.as_object_mut() {
            o.remove("tools");
            o.remove("packs");
        }
        println!("{path} -> {reply}");
    }
}
