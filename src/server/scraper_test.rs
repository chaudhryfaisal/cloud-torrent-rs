//! Tests for the torrent scrapers defined in `scraper-config.json`.
//!
//! Each scraper is exercised through the real `search_scraper` code path in
//! `scraper.rs` by spinning up a tiny local mock HTTP server that returns a
//! representative response body (HTML or JSON). This validates the URL
//! templating, header handling and the CSS/JSON extraction logic for every
//! provider without depending on the live sites being reachable.
//!
//! Live, network-dependent smoke tests are provided as `#[ignore]`d tests so
//! they can be run on demand with `cargo test -- --ignored`.

use crate::server::scraper::{load_scraper_config, search_scraper};
use axum::{
    Router,
    http::header,
    response::IntoResponse,
    routing::any,
};
use serde_json::{json, Map, Value};

// ----------------------------------------------------------------------------
// Fixtures
// ----------------------------------------------------------------------------

/// Real Nyaa search result row (structure matches nyaa.si).
const NYAA_FIXTURE: &str = r#"<!DOCTYPE html><html><head><title>x</title></head><body>
<table class="torrent-list"><tbody>
<tr class="default">
<td><a href="/?c=6_1"><img class="category-icon" src="/x.png" alt="cat"></a></td>
<td colspan="2"><a href="/view/96659" title="Koha Live CD Release 3 (3.0.4 Ubuntu 9.10 Desktop x86)">Koha Live CD Release 3</a></td>
<td class="text-center"><a href="/download/96659.torrent"><i class="fa fa-download"></i></a>
<a href="magnet:?xt=urn:btih:45008e48c8800b7d7643337b2e70a634e4c69f6a&amp;dn=Koha"><i class="fa fa-magnet"></i></a></td>
<td class="text-center">624.0 MiB</td>
<td class="text-center" data-timestamp="1257231780">2009-11-03 07:03</td>
<td class="text-center">5</td>
<td class="text-center">2</td>
<td class="text-center">1</td>
</tr>
</tbody></table>
</body></html>"#;

/// Real The Pirate Bay (apibay.org) JSON result.
const TPB_FIXTURE: &str = r#"[{"id":"81462446","name":"Clinton D., Negus C. Ubuntu Linux Bible 11ed 2025","info_hash":"232CD67EB3FFBD7C37BF9EC3EE887417E5AE1EE6","leechers":"0","seeders":"40","size":"8554738","num_files":"1","username":"andryold1","added":"1765526528","status":"vip","category":"601","imdb":""}]"#;

/// Representative EZTV search result row (matches eztv `forum_header_border` markup).
const EZTV_FIXTURE: &str = r#"<!DOCTYPE html><html><body>
<table><tbody>
<tr class="forum_header_border">
<td class="forum_thread_post"><a href="/forum/">a</a></td>
<td class="forum_thread_post"><a class="epinfo" href="/ep/12345/Ubuntu-22-04">Ubuntu 22.04 LTS</a></td>
<td class="forum_thread_post"><a class="magnet" href="magnet:?xt=urn:btih:AAAA1111BBBB2222CCCC3333DDDD4444">Magnet</a></td>
<td class="forum_thread_post">1.5 GB</td>
<td class="forum_thread_post">2</td>
<td class="forum_thread_post"><font>42</font></td>
</tr>
</tbody></table>
</body></html>"#;

/// Representative UIndex search result row (matches `table.maintable` markup).
const UINDEX_FIXTURE: &str = r#"<!DOCTYPE html><html><body>
<table class="maintable"><tbody>
<tr><th>Cat</th><th>Name</th><th>Size</th><th>Seed</th><th>Peer</th></tr>
<tr>
<td>1</td>
<td><a href="/details.php?id=12345">Ubuntu 24.04 ISO</a> <a href="magnet:?xt=urn:btih:EEEE5555FFFF6666">mag</a></td>
<td>2.0 GB</td>
<td>10</td>
<td>5</td>
</tr>
</tbody></table>
</body></html>"#;

// ----------------------------------------------------------------------------
// Helpers
// ----------------------------------------------------------------------------

/// Spawn a mock HTTP server that returns `body` (with `content_type`) for any GET.
async fn mock_server(body: &'static str, content_type: &'static str) -> String {
    let body = body.to_string();
    let ct = content_type.to_string();
    let app = Router::new().fallback(any(move || {
        let body = body.clone();
        let ct = ct.clone();
        async move { ([(header::CONTENT_TYPE, ct)], body).into_response() }
    }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    format!("http://{addr}")
}

/// Mock a FlareSolverr `/v1` endpoint: it echoes `target_response` as the
/// solved `solution.response` regardless of the requested URL.
async fn flaresolverr_mock(target_response: &'static str) -> String {
    let resp = target_response.to_string();
    let app = Router::new().fallback(any(move || {
        let resp = resp.clone();
        async move {
            let envelope = json!({
                "status": "ok",
                "solution": {
                    "url": "https://example.com/",
                    "status": 200,
                    "headers": {},
                    "response": resp,
                    "cookies": []
                },
                "message": ""
            });
            (
                [(header::CONTENT_TYPE, "application/json".to_string())],
                envelope.to_string(),
            )
        }
    }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    format!("http://{addr}")
}

fn nyaa_config(base: &str) -> (String, Value) {
    (
        "nyaa".to_string(),
        json!({
            "name": "Nyaa",
            "url": format!("{base}/?f=0&c=0_0&s=seeders&o=desc&q={{query}}&p=1"),
            "list": "table.torrent-list > tbody > tr",
            "result": {
                "name": ["td:nth-of-type(2) a:not([class])", ""],
                "path": ["td:nth-of-type(2) a:not([class])", "@href"],
                "magnet": ["td:nth-of-type(3) a[href^=\"magnet:\"]", "@href"],
                "size": "td:nth-of-type(4)",
                "seeds": "td:nth-of-type(6)",
                "peers": "td:nth-of-type(7)"
            }
        }),
    )
}

fn thepiratebay_config(base: &str) -> (String, Value) {
    (
        "thepiratebay".to_string(),
        json!({
            "name": "The Pirate Bay",
            "url": format!("{base}/q.php?q={{query}}&cat=0"),
            "json": true,
            "result": {
                "name": "name",
                "infohash": "info_hash",
                "size": "size",
                "seeds": "seeders",
                "peers": "leechers"
            }
        }),
    )
}

fn eztv_config(base: &str) -> (String, Value) {
    (
        "eztv".to_string(),
        json!({
            "name": "EZTV",
            "url": format!("{base}/search/{{query}}"),
            "list": "table tr.forum_header_border",
            "result": {
                "name": "a.epinfo",
                "url": ["a.epinfo", "@href"],
                "magnet": ["a.magnet", "@href"],
                "size": "td:nth-of-type(4)",
                "seeds": "td:nth-of-type(6) font"
            }
        }),
    )
}

fn uindex_config(base: &str) -> (String, Value) {
    (
        "uindex".to_string(),
        json!({
            "name": "uindex",
            "url": format!("{base}/search.php?search={{query}}"),
            "list": "table.maintable tr:not(:first-child)",
            "result": {
                "name": "td:nth-child(2) a[href^='/details.php']",
                "url": ["td:nth-child(2) a[href^='/details.php']", "@href"],
                "magnet": ["td:nth-child(2) a[href^='magnet:']", "@href"],
                "size": "td:nth-child(3)",
                "seeds": "td:nth-child(4)",
                "peers": "td:nth-child(5)"
            }
        }),
    )
}

/// Assert that a parsed item has the expected core fields.
fn assert_item(item: &Value, name: &str, magnet_prefix: &str) {
    assert!(item.is_object(), "item should be an object");
    assert_eq!(item["name"], name, "unexpected name");
    let magnet = item["magnet"].as_str().expect("magnet should be a string");
    assert!(
        magnet.starts_with(magnet_prefix),
        "magnet should start with `{magnet_prefix}`, got `{magnet}`"
    );
    assert!(item["provider"].is_string(), "provider should be set");
}

// ----------------------------------------------------------------------------
// Fixture-based (deterministic) tests
// ----------------------------------------------------------------------------

#[tokio::test]
async fn test_scraper_nyaa() {
    let base = mock_server(NYAA_FIXTURE, "text/html").await;
    let (key, val) = nyaa_config(&base);
    let mut config = Map::new();
    config.insert(key, val);

    let results = search_scraper("ubuntu", Some("nyaa".to_string()), &config)
        .await
        .expect("search should succeed");

    assert!(!results.is_empty(), "expected at least one nyaa result");
    assert_item(&results[0], "Koha Live CD Release 3", "magnet:");
    assert_eq!(results[0]["size"], "624.0 MiB");
    assert_eq!(results[0]["seeds"], "5");
    assert_eq!(results[0]["peers"], "2");
    assert_eq!(results[0]["path"], "/view/96659");
}

#[tokio::test]
async fn test_scraper_thepiratebay() {
    let base = mock_server(TPB_FIXTURE, "application/json").await;
    let (key, val) = thepiratebay_config(&base);
    let mut config = Map::new();
    config.insert(key, val);

    let results = search_scraper("ubuntu", Some("thepiratebay".to_string()), &config)
        .await
        .expect("search should succeed");

    assert!(!results.is_empty(), "expected at least one TPB result");
    assert_item(
        &results[0],
        "Clinton D., Negus C. Ubuntu Linux Bible 11ed 2025",
        "magnet:?xt=urn:btih:232CD67EB3FFBD7C37BF9EC3EE887417E5AE1EE6",
    );
    assert_eq!(results[0]["size"], "8554738");
    assert_eq!(results[0]["seeds"], "40");
    assert_eq!(results[0]["peers"], "0");
}

#[tokio::test]
async fn test_scraper_eztv() {
    let base = mock_server(EZTV_FIXTURE, "text/html").await;
    let (key, val) = eztv_config(&base);
    let mut config = Map::new();
    config.insert(key, val);

    let results = search_scraper("ubuntu", Some("eztv".to_string()), &config)
        .await
        .expect("search should succeed");

    assert!(!results.is_empty(), "expected at least one EZTV result");
    assert_item(&results[0], "Ubuntu 22.04 LTS", "magnet:");
    assert_eq!(results[0]["size"], "1.5 GB");
    assert_eq!(results[0]["seeds"], "42");
    assert_eq!(results[0]["url"], "/ep/12345/Ubuntu-22-04");
}

#[tokio::test]
async fn test_scraper_uindex() {
    let base = mock_server(UINDEX_FIXTURE, "text/html").await;
    let (key, val) = uindex_config(&base);
    let mut config = Map::new();
    config.insert(key, val);

    let results = search_scraper("ubuntu", Some("uindex".to_string()), &config)
        .await
        .expect("search should succeed");

    assert!(!results.is_empty(), "expected at least one UIndex result");
    assert_item(&results[0], "Ubuntu 24.04 ISO", "magnet:");
    assert_eq!(results[0]["size"], "2.0 GB");
    assert_eq!(results[0]["seeds"], "10");
    assert_eq!(results[0]["peers"], "5");
    assert_eq!(results[0]["url"], "/details.php?id=12345");
}

#[tokio::test]
async fn test_scraper_unknown_provider_returns_empty() {
    let base = mock_server(NYAA_FIXTURE, "text/html").await;
    let (key, val) = nyaa_config(&base);
    let mut config = Map::new();
    config.insert(key, val);

    let results = search_scraper("ubuntu", Some("does-not-exist".to_string()), &config)
        .await
        .expect("search should succeed");
    assert!(results.is_empty(), "unknown provider should yield no results");
}

#[tokio::test]
async fn test_scraper_eztv_via_flaresolverr() {
    // Simulate a FlareSolverr instance that solves the Cloudflare challenge
    // and returns the scraped HTML body.
    let fs_base = flaresolverr_mock(EZTV_FIXTURE).await;
    unsafe { std::env::set_var("FLARESOLVERR_URL", &fs_base) };

    let (key, val) = eztv_config(&fs_base); // url is ignored by the mock
    let mut val = val;
    // Force the flaresolverr flag on for this provider.
    val["flaresolverr"] = json!(true);
    let mut config = Map::new();
    config.insert(key, val);

    let results = search_scraper("ubuntu", Some("eztv".to_string()), &config)
        .await
        .expect("search should succeed");

    assert!(
        !results.is_empty(),
        "expected at least one EZTV result via FlareSolverr"
    );
    assert_item(&results[0], "Ubuntu 22.04 LTS", "magnet:");
    assert_eq!(results[0]["size"], "1.5 GB");
    assert_eq!(results[0]["seeds"], "42");

    unsafe { std::env::remove_var("FLARESOLVERR_URL") };
}

// ----------------------------------------------------------------------------
// Live (network-dependent) smoke tests — run with `cargo test -- --ignored`
// ----------------------------------------------------------------------------

#[tokio::test]
#[ignore = "hits live torrent sites; enable with --ignored"]
async fn test_live_nyaa() {
    let config = load_scraper_config("", false).await;
    let results = search_scraper("ubuntu", Some("nyaa".to_string()), &config)
        .await
        .expect("search should succeed");
    assert!(!results.is_empty(), "live nyaa returned no results");
    assert_item(&results[0], results[0]["name"].as_str().unwrap(), "magnet:");
}

#[tokio::test]
#[ignore = "hits live torrent sites; enable with --ignored"]
async fn test_live_thepiratebay() {
    let config = load_scraper_config("", false).await;
    let results = search_scraper("ubuntu", Some("thepiratebay".to_string()), &config)
        .await
        .expect("search should succeed");
    assert!(!results.is_empty(), "live TPB returned no results");
}

#[tokio::test]
#[ignore = "hits live torrent sites; enable with --ignored"]
async fn test_live_eztv() {
    let config = load_scraper_config("", false).await;
    let results = search_scraper("ubuntu", Some("eztv".to_string()), &config)
        .await
        .expect("search should succeed");
    assert!(!results.is_empty(), "live EZTV returned no results");
}

#[tokio::test]
#[ignore = "hits live torrent sites; enable with --ignored"]
async fn test_live_uindex() {
    let config = load_scraper_config("", false).await;
    let results = search_scraper("ubuntu", Some("uindex".to_string()), &config)
        .await
        .expect("search should succeed");
    assert!(!results.is_empty(), "live UIndex returned no results");
}
