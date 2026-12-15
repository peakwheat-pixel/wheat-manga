use super::book_titles::{network_hint, valid, Candidate};
use super::gemini_title::Evidence;
use crate::error::{AppError, AppResult};
use serde_json::{json, Value};

fn normalized(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

pub(super) fn same(a: &str, b: &str) -> bool {
    let a = normalized(a);
    !a.is_empty() && a == normalized(b)
}

fn list(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}

async fn fetch(site: &str, request: reqwest::RequestBuilder) -> AppResult<Value> {
    let response = request
        .header(
            "User-Agent",
            concat!(
                "wheat-translator/",
                env!("CARGO_PKG_VERSION"),
                " (https://github.com/peakwheat-pixel/wheat-manga)"
            ),
        )
        .timeout(std::time::Duration::from_secs(14))
        .send()
        .await
        .map_err(|e| AppError::Validation(format!("{site}：{}", network_hint(&e))))?;
    if !response.status().is_success() {
        return Err(AppError::Validation(format!(
            "{site} 返回 {}，请稍后再试",
            response.status()
        )));
    }
    let bytes = crate::ai::http_plugin::read_bounded_bytes(response, 3 * 1024 * 1024).await?;
    Ok(serde_json::from_slice(&bytes)?)
}

fn add(rows: &mut Vec<Candidate>, name: &str, alias: &str, site: &str, url: &str) {
    let alias = alias.trim();
    if !valid(alias)
        || same(alias, name)
        || !alias.chars().any(|c| ('一'..='鿿').contains(&c))
        || alias
            .chars()
            .any(|c| ('ぁ'..='ヿ').contains(&c) || ('가'..='힣').contains(&c))
        || rows.iter().any(|r| r.title == alias)
    {
        return;
    }
    rows.push(Candidate {
        title: alias.into(),
        original: name.into(),
        id: None,
        evidence: Some(Evidence {
            sources: vec![(site.into(), url.into())],
            suggestions: vec![],
        }),
    });
}

fn aliases(rows: &mut Vec<Candidate>, name: &str, detail: &Value, id: u64) {
    let names = list(&detail["associated"])
        .iter()
        .filter_map(|v| v["title"].as_str())
        .chain(detail["title"].as_str())
        .collect::<Vec<_>>();
    if !names.iter().any(|s| same(s, name)) {
        return;
    }
    let url = detail["url"]
        .as_str()
        .filter(|u| u.starts_with("https://www.mangaupdates.com/series/"))
        .map(str::to_owned)
        .unwrap_or_else(|| format!("https://api.mangaupdates.com/v1/series/{id}"));
    for alias in names {
        add(rows, name, alias, "MangaUpdates", &url)
    }
}

pub(super) async fn updates(name: &str) -> AppResult<Vec<Candidate>> {
    const ROOT: &str = "https://api.mangaupdates.com/v1/series";
    let client = crate::security::endpoint::client_for_url(ROOT)?;
    let result = fetch(
        "MangaUpdates",
        client
            .post(format!("{ROOT}/search"))
            .json(&json!({"search":name,"perpage":10})),
    )
    .await?;
    let mut rows = vec![];
    for id in list(&result["results"])
        .iter()
        .filter(|r| {
            same(r["hit_title"].as_str().unwrap_or_default(), name)
                || same(r["record"]["title"].as_str().unwrap_or_default(), name)
        })
        .filter_map(|r| r["record"]["series_id"].as_u64())
        .take(2)
    {
        let detail = fetch("MangaUpdates", client.get(format!("{ROOT}/{id}"))).await?;
        aliases(&mut rows, name, &detail, id);
    }
    Ok(rows)
}

fn dex_rows(name: &str, result: &Value) -> Vec<Candidate> {
    let mut rows = vec![];
    for item in list(&result["data"]) {
        let Some(id) = item["id"]
            .as_str()
            .and_then(|v| uuid::Uuid::parse_str(v).ok())
        else {
            continue;
        };
        let attrs = &item["attributes"];
        let titles = std::iter::once(&attrs["title"]).chain(list(&attrs["altTitles"]));
        if !titles
            .clone()
            .filter_map(Value::as_object)
            .flat_map(|o| o.values())
            .filter_map(Value::as_str)
            .any(|s| same(s, name))
        {
            continue;
        }
        for title in titles {
            for lang in ["zh", "zh-hk", "zh-tw"] {
                if let Some(alias) = title[lang].as_str() {
                    add(
                        &mut rows,
                        name,
                        alias,
                        "MangaDex",
                        &format!("https://mangadex.org/title/{id}"),
                    );
                }
            }
        }
    }
    rows
}

pub(super) async fn dex(name: &str) -> AppResult<Vec<Candidate>> {
    let url = "https://api.mangadex.org/manga";
    let client = crate::security::endpoint::client_for_url(url)?;
    let result = fetch(
        "MangaDex",
        client.get(url).query(&[("title", name), ("limit", "12")]),
    )
    .await?;
    Ok(dex_rows(name, &result))
}

#[tauri::command]
pub fn open_gemini_web() -> AppResult<()> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        std::process::Command::new("explorer.exe")
            .arg("https://gemini.google.com/app")
            .creation_flags(0x08000000)
            .spawn()?;
        Ok(())
    }
    #[cfg(not(windows))]
    Err(AppError::Validation(
        "请在浏览器打开 https://gemini.google.com/app".into(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reject_unrelated_and_cross_check_aliases() {
        assert!(!same("건물마다 컨셉이 다름", "오늘의 컨셉"));
        let mut rows = vec![];
        let detail = json!({"associated":[{"title":"테스트 작품"},{"title":"作品別名"},{"title":"テスト作品"}]});
        aliases(&mut rows, "其他", &detail, 1);
        assert!(rows.is_empty());
        aliases(&mut rows, "테스트작품", &detail, 1);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].title, "作品別名");
        let dex = json!({"data":[{"id":uuid::Uuid::new_v4().to_string(),"attributes":{"title":{"en":"Test"},"altTitles":[{"zh":"测试"}]}}]});
        assert!(dex_rows("test 2", &dex).is_empty());
        assert_eq!(dex_rows("Test", &dex)[0].title, "测试");
    }
}
