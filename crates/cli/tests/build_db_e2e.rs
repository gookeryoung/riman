//! `rimsort build-db` 的端到端行为（ADR 0001 P3 / S0004 §1）：
//! 本地 stub 模拟 Steam WebAPI，覆盖分页发现、详情 / 缺失子项、DLC 条目、
//! 覆盖与合并语义、限额与 API key 来源优先级。

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};

const KEY: &str = "0123456789abcdef0123456789abcdef";

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("时间")
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "rimsort-cli-build-db-{tag}-{}-{unique}",
            std::process::id()
        ));
        std::fs::create_dir_all(path.join("dbs")).expect("建目录");
        Self { path }
    }

    fn dbs(&self) -> PathBuf {
        self.path.join("dbs")
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn run_build(data_dir: &Path, extra: &[&str], env_key: Option<&str>) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_rimsort"));
    command
        .arg("build-db")
        .arg("--data-dir")
        .arg(data_dir)
        .env_remove("RIMSORT_STEAM_API_KEY")
        .env_remove("RIMSORT_HOME")
        .env_remove("RIMSORT_DEV");
    if let Some(key) = env_key {
        command.env("RIMSORT_STEAM_API_KEY", key);
    }
    for arg in extra {
        command.arg(arg);
    }
    command.output().expect("运行 rimsort build-db")
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut decoded = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'+' => {
                decoded.push(b' ');
                index += 1;
            }
            b'%' if index + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[index + 1..index + 3])
                    .ok()
                    .and_then(|text| u8::from_str_radix(text, 16).ok());
                if let Some(byte) = hex {
                    decoded.push(byte);
                    index += 3;
                } else {
                    decoded.push(bytes[index]);
                    index += 1;
                }
            }
            other => {
                decoded.push(other);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

fn parse_query(query: &str) -> Vec<(String, String)> {
    query
        .split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            (percent_decode(key), percent_decode(value))
        })
        .collect()
}

fn detail_json(pfid: &str) -> Value {
    match pfid {
        "101" => json!({
            "publishedfileid": "101",
            "result": 1,
            "title": "Alpha Title",
            "tags": [{"tag": "1.5"}, {"tag": "1.4"}],
            "children": [
                {"publishedfileid": "102"},
                {"publishedfileid": "999"}
            ]
        }),
        "102" => json!({
            "publishedfileid": "102",
            "result": 1,
            "title": "Beta Title",
            "tags": [],
            "children": []
        }),
        "103" => json!({
            "publishedfileid": "103",
            "result": 1,
            "title": "Gamma Title",
            "tags": [],
            "children": [{"publishedfileid": "102"}]
        }),
        "104" => json!({
            "publishedfileid": "104",
            "result": 9,
            "title": "Removed Mod",
            "tags": [],
            "children": []
        }),
        "999" => json!({
            "publishedfileid": "999",
            "result": 1,
            "title": "Missing Child",
            "tags": [],
            "children": []
        }),
        other => json!({
            "publishedfileid": other,
            "result": 1,
            "title": "Other Title",
            "tags": [],
            "children": []
        }),
    }
}

/// 启动本地 Steam WebAPI stub；返回根地址与每次 GetDetails 请求的 pfid 列表（已排序）。
fn spawn_stub() -> (String, Arc<Mutex<Vec<Vec<String>>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("绑定 stub 端口");
    let addr = listener.local_addr().expect("stub 地址");
    let requests = Arc::new(Mutex::new(Vec::new()));
    let log = requests.clone();

    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut request_line = String::new();
            {
                let mut reader = BufReader::new(stream.try_clone().expect("复制连接"));
                if reader.read_line(&mut request_line).is_err() {
                    continue;
                }
                loop {
                    let mut header = String::new();
                    match reader.read_line(&mut header) {
                        Ok(0) => break,
                        Ok(_) if header == "\r\n" || header == "\n" => break,
                        Ok(_) => {}
                        Err(_) => break,
                    }
                }
            }
            let target = request_line
                .split_whitespace()
                .nth(1)
                .unwrap_or("/")
                .to_string();
            let (path, query) = target.split_once('?').unwrap_or((&target, ""));
            let params = parse_query(query);
            let body = if path == "/IPublishedFileService/QueryFiles/v1/" {
                let cursor = params
                    .iter()
                    .find(|(key, _)| key == "cursor")
                    .map(|(_, value)| value.as_str())
                    .unwrap_or("*");
                let (ids, next): (Vec<&str>, &str) = match cursor {
                    "*" => (vec!["101", "102", "102"], "page2"),
                    "page2" => (vec!["103", "104"], ""),
                    _ => (Vec::new(), ""),
                };
                let items: Vec<Value> = ids
                    .iter()
                    .map(|id| json!({"publishedfileid": id}))
                    .collect();
                json!({
                    "response": {
                        "total": 4,
                        "next_cursor": next,
                        "publishedfiledetails": items
                    }
                })
            } else if path == "/IPublishedFileService/GetDetails/v1/" {
                let mut ids: Vec<String> = params
                    .iter()
                    .filter(|(key, _)| key.starts_with("publishedfileids["))
                    .map(|(_, value)| value.clone())
                    .collect();
                ids.sort();
                log.lock().expect("记录请求").push(ids.clone());
                let items: Vec<Value> = ids.iter().map(|id| detail_json(id)).collect();
                json!({
                    "response": {
                        "resultcount": items.len(),
                        "publishedfiledetails": items
                    }
                })
            } else {
                json!({})
            };
            let body = body.to_string();
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(response.as_bytes());
            let _ = stream.flush();
        }
    });

    (format!("http://{addr}"), requests)
}

#[test]
fn missing_api_key_fails_with_guidance() {
    let temp = TempDir::new("missing-key");
    let output = temp.path.join("out.json");
    let result = run_build(
        &temp.path,
        &[
            "--output",
            output.to_str().expect("路径"),
            "--api-base",
            "http://127.0.0.1:1",
        ],
        None,
    );
    assert_eq!(result.status.code(), Some(1));
    let text = stderr(&result);
    assert!(text.contains("--api-key"), "{text}");
    assert!(text.contains("RIMSORT_STEAM_API_KEY"), "{text}");
    assert!(!output.exists(), "失败时不能产出文件");
}

#[test]
fn update_requires_existing_database() {
    let temp = TempDir::new("update-missing");
    let output = temp.path.join("missing.json");
    let result = run_build(
        &temp.path,
        &[
            "--update",
            "--api-key",
            KEY,
            "--output",
            output.to_str().expect("路径"),
            "--api-base",
            "http://127.0.0.1:1",
        ],
        None,
    );
    assert_eq!(result.status.code(), Some(1));
    assert!(
        stderr(&result).contains("无法更新不存在的数据库"),
        "{}",
        stderr(&result)
    );
}

#[test]
fn full_build_uses_settings_key_and_writes_database() {
    let temp = TempDir::new("full");
    let (base, _requests) = spawn_stub();
    std::fs::write(
        temp.path.join("settings.json"),
        json!({"schema_version": 1, "steam_apikey": KEY}).to_string(),
    )
    .expect("写设置");
    let output = temp.dbs().join("steamDB.json");

    let result = run_build(
        &temp.path,
        &[
            "--output",
            output.to_str().expect("路径"),
            "--api-base",
            &base,
            "--no-dlc-data",
            "--quiet",
        ],
        None,
    );
    assert_eq!(result.status.code(), Some(0), "stderr：{}", stderr(&result));
    assert!(
        stderr(&result).trim().is_empty(),
        "quiet 不应打印进度：{}",
        stderr(&result)
    );
    let text = stdout(&result);
    assert!(text.contains("Steam 库已写入"), "{text}");

    let saved: Value =
        serde_json::from_slice(&std::fs::read(&output).expect("读回库")).expect("JSON");
    assert!(saved["version"].as_i64().unwrap_or(0) > 1_700_000_000);
    let database = saved["database"].as_object().expect("database 对象");
    assert_eq!(
        database.len(),
        6 + 5,
        "6 个 DLC + 5 个 Workshop 条目：{saved}"
    );
    assert_eq!(database["294100"]["appid"], true);
    assert_eq!(database["294100"]["packageid"], "ludeon.rimworld");
    assert_eq!(database["294100"]["name"], "RimWorld");

    assert_eq!(database["101"]["steamName"], "Alpha Title");
    assert_eq!(database["101"]["tags"][0]["tag"], "1.4");
    assert_eq!(database["101"]["tags"][1]["tag"], "1.5");
    assert_eq!(database["101"]["dependencies"]["102"][0], "Beta Title");
    assert_eq!(database["101"]["dependencies"]["999"][0], "Missing Child");
    assert_eq!(database["102"]["steamName"], "Beta Title");
    assert_eq!(database["103"]["steamName"], "Gamma Title");
    assert_eq!(database["103"]["dependencies"]["102"][0], "Beta Title");
    assert_eq!(database["104"]["unpublished"], true);
    assert_eq!(database["999"]["steamName"], "Missing Child");
}

#[test]
fn update_merges_and_keeps_local_fields() {
    let temp = TempDir::new("update");
    let (base, _requests) = spawn_stub();
    let output = temp.dbs().join("steamDB.json");
    std::fs::write(
        &output,
        json!({
            "version": 1,
            "database": {
                "101": {"packageId": "Alpha.Mod", "customField": "keep", "steamName": "old alpha"},
                "777": {"packageId": "Old.Mod"}
            }
        })
        .to_string(),
    )
    .expect("写种子库");

    let result = run_build(
        &temp.path,
        &[
            "--update",
            "--api-key",
            KEY,
            "--output",
            output.to_str().expect("路径"),
            "--api-base",
            &base,
            "--no-dlc-data",
            "--quiet",
        ],
        None,
    );
    assert_eq!(result.status.code(), Some(0), "stderr：{}", stderr(&result));
    assert!(
        stdout(&result).contains("Steam 库已更新"),
        "{}",
        stdout(&result)
    );

    let saved: Value =
        serde_json::from_slice(&std::fs::read(&output).expect("读回库")).expect("JSON");
    assert!(saved["version"].as_i64().unwrap_or(0) > 1_797_000_000);
    assert_eq!(saved["database"]["101"]["packageId"], "Alpha.Mod");
    assert_eq!(saved["database"]["101"]["customField"], "keep");
    assert_eq!(saved["database"]["101"]["steamName"], "Alpha Title");
    assert_eq!(saved["database"]["777"]["packageId"], "Old.Mod");
    assert_eq!(saved["database"]["102"]["steamName"], "Beta Title");
}

#[test]
fn overwrite_is_default_and_limit_caps_selection() {
    let temp = TempDir::new("overwrite-limit");
    let (base, requests) = spawn_stub();
    let output = temp.dbs().join("steamDB.json");
    std::fs::write(
        &output,
        json!({"version": 1, "database": {"777": {"packageId": "Old.Mod"}}}).to_string(),
    )
    .expect("写种子库");

    let result = run_build(
        &temp.path,
        &[
            "--limit",
            "1",
            "--output",
            output.to_str().expect("路径"),
            "--api-base",
            &base,
            "--no-dlc-data",
            "--quiet",
        ],
        Some(KEY),
    );
    assert_eq!(result.status.code(), Some(0), "stderr：{}", stderr(&result));
    assert!(
        stdout(&result).contains("Steam 库已写入：9 条"),
        "{}",
        stdout(&result)
    );

    let saved: Value =
        serde_json::from_slice(&std::fs::read(&output).expect("读回库")).expect("JSON");
    let database = saved["database"].as_object().expect("database 对象");
    assert_eq!(database.len(), 6 + 3, "6 个 DLC + 101 及其两个缺失子项");
    assert!(!database.contains_key("103"), "限额只取第一个条目");
    assert!(!database.contains_key("104"));
    assert!(!database.contains_key("777"), "默认覆盖，旧条目应消失");
    assert_eq!(database["999"]["steamName"], "Missing Child");

    let requests = requests.lock().expect("读请求记录");
    assert_eq!(
        requests.first().map(Vec::as_slice),
        Some(&["101".to_string()][..])
    );
    assert_eq!(
        requests.get(1).map(Vec::as_slice),
        Some(&["102".to_string(), "999".to_string()][..])
    );
}
