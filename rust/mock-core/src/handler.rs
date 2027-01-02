// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0
//
// JSON-RPC 2.0 envelope parsing and response assembly. Response shapes
// mirror the upstream Core API: https://zaparoo.org/docs/core/api/

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tracing::{debug, info, warn};

use crate::media_state::{self, Notifier};
use crate::{backup, decks, device, files, fixtures, library, music, profiles, readers, ui_events};

#[derive(Deserialize)]
struct RpcRequest {
    method: String,
    #[serde(default)]
    params: Value,
    id: Option<Value>,
}

#[derive(Serialize)]
struct RpcResponse {
    jsonrpc: &'static str,
    id: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<RpcError>,
}

#[derive(Serialize)]
struct RpcError {
    code: i32,
    message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    data: Option<Value>,
}

const FALLBACK_INTERNAL_ERROR: &str = r#"{"jsonrpc":"2.0","id":null,"error":{"code":-32603,"message":"internal serialization error"}}"#;
/// JSON-RPC error code for the mock's domain errors (cancel-with-nothing-
/// running). Not one of the reserved `-326xx` codes; arbitrary but stable.
const DOMAIN_ERROR_CODE: i32 = -32000;

pub fn dispatch(text: &str, notifier: &Notifier) -> String {
    let req: RpcRequest = match serde_json::from_str(text) {
        Ok(r) => r,
        Err(e) => {
            warn!("parse error: {e}");
            return encode(&RpcResponse {
                jsonrpc: "2.0",
                id: Value::Null,
                result: None,
                error: Some(RpcError {
                    code: -32700,
                    message: format!("parse error: {e}"),
                    data: None,
                }),
            });
        }
    };

    debug!(method = %req.method, "rpc");

    // The background slot's, the device's and the UI events' methods
    // answer first; anything else is the rest of the mock's.
    let routed = music::route(&req.method, &req.params, notifier)
        .or_else(|| device::route(&req.method, &req.params, notifier))
        .or_else(|| ui_events::route(&req.method, &req.params, notifier))
        .or_else(|| readers::route(&req.method, &req.params, notifier))
        .or_else(|| profiles::route(&req.method, &req.params, notifier))
        .or_else(|| backup::route(&req.method, &req.params))
        .or_else(|| decks::route(&req.method, &req.params, notifier))
        .or_else(|| files::route(&req.method, &req.params));
    let outcome: Option<Result<Value, String>> = routed.or_else(|| match req.method.as_str() {
        "systems" => Some(Ok(fixtures::systems_response(&req.params))),
        "launchers" => Some(Ok(fixtures::launchers_response())),
        "scrapers" => Some(Ok(fixtures::scrapers_response())),
        "settings" => Some(Ok(fixtures::settings_response())),
        "settings.update" => Some(fixtures::settings_update_response(&req.params)),
        "media.search" => Some(fixtures::media_search_response(&req.params)),
        "media.browse" => Some(Ok(fixtures::media_browse_response(&req.params))),
        "media.active" => Some(Ok(media_state::primary_active())),
        "media.browse.index" => Some(Ok(fixtures::media_browse_index_response(&req.params))),
        "media.versions" => Some(fixtures::media_versions_response(&req.params)),
        "media.similar" => Some(fixtures::media_similar_response(&req.params)),
        "media.recommended" => Some(Ok(fixtures::media_recommended_response(&req.params))),
        "media.lookup" => Some(Ok(fixtures::media_lookup_response(&req.params))),
        "media.meta" => Some(Ok(fixtures::media_meta_response(&req.params))),
        "media.meta.update" => Some(fixtures::media_meta_update_response(&req.params)),
        "media.image" => Some(fixtures::media_image_response(&req.params)),
        "media.asset" => Some(fixtures::media_asset_response(&req.params)),
        "media.tags" => Some(fixtures::media_tags_response(&req.params)),
        "media.tags.update" => Some(library::tags_update(&req.params, notifier)),
        "media.history" => Some(Ok(fixtures::media_history_response(&req.params))),
        "media.history.latest" => Some(Ok(fixtures::media_history_latest_response())),
        "media.history.top" => Some(Ok(fixtures::media_history_top_response(&req.params))),
        "media.artwork.random" => Some(fixtures::media_artwork_random_response(&req.params)),
        "media" => Some(Ok(media_state::media_response())),
        "media.scrape.status" => Some(Ok(media_state::scrape_status_response())),
        "media.generate" => Some(Ok(media_state::start_index(notifier))),
        "media.generate.cancel" => Some(media_state::cancel_index(notifier)),
        "media.scrape" => Some(media_scrape(&req.params, notifier)),
        "media.scrape.cancel" => Some(media_state::cancel_scrape(notifier)),
        "run" => {
            let zap_script = req.params.get("text").and_then(Value::as_str).unwrap_or("");
            info!(%zap_script, "run");
            Some(
                profiles::run_script(zap_script, notifier)
                    .or_else(|| ui_events::run_script(zap_script, notifier))
                    .unwrap_or_else(|| Ok(media_state::start_launch(zap_script, notifier))),
            )
        }
        "version" => Some(Ok(fixtures::version_response())),
        "online.status" => Some(Ok(fixtures::online_status_response())),
        _ => None,
    });

    let response = match outcome {
        Some(Ok(r)) => RpcResponse {
            jsonrpc: "2.0",
            id: req.id.unwrap_or(Value::Null),
            result: Some(r),
            error: None,
        },
        Some(Err(message)) => RpcResponse {
            jsonrpc: "2.0",
            id: req.id.unwrap_or(Value::Null),
            result: None,
            error: Some(RpcError {
                code: DOMAIN_ERROR_CODE,
                data: device::error_category(&message)
                    .or_else(|| profiles::error_category(&message))
                    .map(|category| serde_json::json!({ "category": category })),
                message,
            }),
        },
        None => RpcResponse {
            jsonrpc: "2.0",
            id: req.id.unwrap_or(Value::Null),
            result: None,
            error: Some(RpcError {
                code: -32601,
                message: format!("method not found: {}", req.method),
                data: None,
            }),
        },
    };

    encode(&response)
}

/// `media.scrape` the way Core validates its scope: one of `mediaId`,
/// `file` or `subtree`, and never beside `systems`, an empty list included.
/// The mock has one canned run, so a valid scope starts the same one.
fn media_scrape(params: &Value, notifier: &Notifier) -> Result<Value, String> {
    if let Some(scope) = params.get("scope").filter(|scope| !scope.is_null()) {
        // Exactly one known form: an unknown key is refused, not skipped.
        let form = scope
            .as_object()
            .filter(|fields| fields.len() == 1)
            .and_then(|fields| fields.iter().next());
        let valid = match form {
            Some((key, id)) if key == "mediaId" => id.as_i64().is_some_and(|id| id > 0),
            Some((key, target)) if key == "file" || key == "subtree" => {
                let named = |field: &str| {
                    target
                        .get(field)
                        .and_then(Value::as_str)
                        .is_some_and(|text| !text.is_empty())
                };
                named("system") && named("path")
            }
            _ => false,
        };
        if !valid || params.get("systems").is_some() {
            return Err(
                "use one scope: mediaId, file, or subtree; cannot mix scope and systems".into(),
            );
        }
    }
    info!(%params, "media.scrape");
    let force = params
        .get("force")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    Ok(media_state::start_scrape(force, notifier))
}

fn encode(response: &RpcResponse) -> String {
    serde_json::to_string(response).unwrap_or_else(|_| FALLBACK_INTERNAL_ERROR.to_string())
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::expect_used,
        clippy::unwrap_used,
        reason = "tests should fail-fast on unexpected errors"
    )]

    use serde_json::Value;

    use super::dispatch as dispatch_with_notifier;
    use crate::media_state::Notifier;

    // Every existing test below predates the notifier parameter and has
    // no socket-pump task to receive pushed notifications — route them
    // through a no-op `Notifier` so none of those call sites need to
    // change.
    fn dispatch(text: &str) -> String {
        dispatch_with_notifier(text, &Notifier::noop())
    }

    fn parse(text: &str) -> Value {
        serde_json::from_str(text).expect("dispatch output must be valid JSON")
    }

    #[test]
    fn unknown_method_returns_jsonrpc_error() {
        let req = r#"{"jsonrpc":"2.0","id":"1","method":"not.a.method"}"#;
        let resp = parse(&dispatch(req));
        assert_eq!(resp["jsonrpc"], "2.0");
        assert_eq!(resp["id"], "1");
        assert_eq!(resp["error"]["code"], -32601);
    }

    #[test]
    fn systems_returns_fixture_catalog_with_counts() {
        let req = r#"{"jsonrpc":"2.0","id":"1","method":"systems","params":{}}"#;
        let resp = parse(&dispatch(req));
        let systems = resp["result"]["systems"].as_array().expect("array");
        assert_eq!(systems.len(), 10);
        assert!(systems.iter().all(|system| system["mediaCount"].is_u64()));
    }

    #[test]
    fn systems_filters_and_counts_favorite_tag() {
        let req =
            r#"{"jsonrpc":"2.0","id":"1","method":"systems","params":{"tags":["user:favorite"]}}"#;
        let resp = parse(&dispatch(req));
        let systems = resp["result"]["systems"].as_array().expect("array");
        assert!(!systems.is_empty());
        assert!(systems
            .iter()
            .all(|system| { system["mediaCount"].as_u64().is_some_and(|count| count > 0) }));
        let total = systems
            .iter()
            .filter_map(|system| system["mediaCount"].as_u64())
            .sum::<u64>();
        assert_eq!(total, 20);
    }

    #[test]
    fn vertical_tags_count_and_browse_only_vertical_arcade_games() {
        let req = r#"{"jsonrpc":"2.0","id":"1","method":"systems","params":{"tags":["~search:tate:cw","~search:tate:ccw"]}}"#;
        let resp = parse(&dispatch(req));
        let systems = resp["result"]["systems"].as_array().expect("array");
        assert_eq!(systems.len(), 1);
        assert_eq!(systems[0]["id"], "MAME");
        assert_eq!(systems[0]["mediaCount"], 4);

        let req = r#"{"jsonrpc":"2.0","id":"2","method":"media.browse","params":{"path":"/mock/games/MAME","maxResults":1000,"tags":["~search:tate:cw","~search:tate:ccw"]}}"#;
        let resp = parse(&dispatch(req));
        let names: Vec<&str> = resp["result"]["entries"]
            .as_array()
            .expect("entries")
            .iter()
            .filter_map(|entry| entry["name"].as_str())
            .collect();
        assert_eq!(names.len(), 4, "{names:?}");
        assert!(names.contains(&"Donkey Kong"));
        assert!(!names.contains(&"Street Fighter II"));
    }

    #[test]
    fn media_versions_lists_a_title_with_the_asked_game_current() {
        let req = r#"{"jsonrpc":"2.0","id":"1","method":"media.versions","params":{"system":"MAME","path":"/mock/games/MAME/pang_u.zip"}}"#;
        let resp = parse(&dispatch(req));
        let versions = resp["result"]["versions"].as_array().expect("array");
        assert_eq!(resp["result"]["total"], 2);
        assert_eq!(versions.len(), 2);
        assert!(versions
            .iter()
            .all(|version| version["name"] == "Pang" && version["reason"] == "title"));
        let current: Vec<&Value> = versions
            .iter()
            .filter(|version| version["current"] == true)
            .collect();
        assert_eq!(current.len(), 1);
        assert_eq!(current[0]["path"], "/mock/games/MAME/pang_u.zip");

        let req = r#"{"jsonrpc":"2.0","id":"1","method":"media.versions","params":{"mediaId":1,"maxResults":1}}"#;
        let resp = parse(&dispatch(req));
        assert_eq!(resp["result"]["total"], 1);
        assert_eq!(resp["result"]["versions"][0]["current"], true);

        let req = r#"{"jsonrpc":"2.0","id":"1","method":"media.versions","params":{"system":"NES","path":"/nope.nes"}}"#;
        assert!(parse(&dispatch(req))["error"].is_object());
    }

    #[test]
    fn media_similar_lists_other_titles_with_reasons() {
        let req = r#"{"jsonrpc":"2.0","id":"1","method":"media.similar","params":{"mediaId":1,"maxResults":3}}"#;
        let resp = parse(&dispatch(req));
        let results = resp["result"]["results"].as_array().expect("array");
        assert!(!results.is_empty() && results.len() <= 3);
        assert!(results.iter().all(|game| game["mediaId"] != 1));
        assert!(results.iter().all(|game| game["reasons"].is_array()));

        let req = r#"{"jsonrpc":"2.0","id":"1","method":"media.similar","params":{}}"#;
        assert!(parse(&dispatch(req))["error"].is_object());
    }

    #[test]
    fn media_recommended_sends_one_queue() {
        let req = r#"{"jsonrpc":"2.0","id":"1","method":"media.recommended","params":{"layout":"queue","maxResults":5}}"#;
        let resp = parse(&dispatch(req));
        let sections = resp["result"]["sections"].as_array().expect("array");
        assert_eq!(sections.len(), 1);
        assert_eq!(sections[0]["kind"], "queue");
        let items = sections[0]["items"].as_array().expect("items");
        assert_eq!(items.len(), 5);
        assert_eq!(items[0]["signal"], "played");
        assert!(items[0]["seed"]["name"].is_string());
        assert!(items[4]["seed"].is_null());
    }

    #[test]
    fn launchers_returns_fixture_launchers() {
        let req = r#"{"jsonrpc":"2.0","id":"1","method":"launchers","params":{}}"#;
        let resp = parse(&dispatch(req));
        let launchers = resp["result"]["launchers"].as_array().expect("array");
        assert!(!launchers.is_empty());
        assert!(launchers.iter().any(|l| l["systemId"] == "SNES"));
    }

    #[test]
    fn settings_update_replaces_system_defaults() {
        let update = r#"{"jsonrpc":"2.0","id":"1","method":"settings.update","params":{"systemDefaults":[{"system":"NES","launcher":"nestopia"}]}}"#;
        let resp = parse(&dispatch(update));
        assert!(resp["result"].is_null());

        let req = r#"{"jsonrpc":"2.0","id":"2","method":"settings","params":{}}"#;
        let resp = parse(&dispatch(req));
        let defaults = resp["result"]["systemDefaults"].as_array().expect("array");
        assert_eq!(defaults.len(), 1);
        assert_eq!(defaults[0]["system"], "NES");
        assert_eq!(defaults[0]["launcher"], "nestopia");
    }

    #[test]
    fn settings_update_keeps_the_launcher_preference_like_core() {
        let set = |list: &str| {
            parse(&dispatch(&format!(
                r#"{{"jsonrpc":"2.0","id":"1","method":"settings.update","params":{{"launcherPreference":{list}}}}}"#
            )))
        };
        let stored = || {
            parse(&dispatch(
                r#"{"jsonrpc":"2.0","id":"2","method":"settings","params":{}}"#,
            ))["result"]["launcherPreference"]
                .clone()
        };
        assert!(set(r#"["retroachievements","snes9x"]"#)["result"].is_null());
        assert_eq!(stored(), serde_json::json!(["retroachievements", "snes9x"]));
        let refused = set(r#"["Nope"]"#);
        assert!(
            refused["error"].is_object(),
            "an unknown entry refuses the list"
        );
        assert_eq!(stored(), serde_json::json!(["retroachievements", "snes9x"]));
        assert!(set("[]")["result"].is_null());
        assert_eq!(stored(), serde_json::json!([]));
    }

    #[test]
    fn media_search_filters_by_system() {
        let req = r#"{"jsonrpc":"2.0","id":"1","method":"media.search","params":{"systems":["NES"],"maxResults":100}}"#;
        let resp = parse(&dispatch(req));
        let results = resp["result"]["results"].as_array().expect("array");
        assert!(!results.is_empty());
        assert!(results
            .iter()
            .all(|g| g["system"]["id"].as_str() == Some("NES")));
        assert!(results.iter().all(|g| g["hasCover"].is_boolean()));
    }

    #[test]
    fn media_search_matches_every_query_word_against_the_name_slug() {
        let all = parse(&dispatch(
            r#"{"jsonrpc":"2.0","id":"1","method":"media.search","params":{"maxResults":1000}}"#,
        ));
        let all = all["result"]["results"].as_array().expect("array").clone();
        let name = all[0]["name"].as_str().expect("name").to_string();
        let word = name.split_whitespace().next().expect("word").to_uppercase();
        let req = serde_json::json!({
            "jsonrpc": "2.0", "id": "2", "method": "media.search",
            "params": { "query": format!(" {word}! "), "maxResults": 1000 },
        });
        let resp = parse(&dispatch(&req.to_string()));
        let results = resp["result"]["results"].as_array().expect("array");
        assert!(!results.is_empty() && results.len() < all.len());
        assert!(results.iter().any(|g| g["name"] == name.as_str()));

        let none = serde_json::json!({
            "jsonrpc": "2.0", "id": "3", "method": "media.search",
            "params": { "query": format!("{word} zzzzqqqq"), "maxResults": 1000 },
        });
        let resp = parse(&dispatch(&none.to_string()));
        assert!(resp["result"]["results"]
            .as_array()
            .expect("array")
            .is_empty());
    }

    #[test]
    fn media_search_groups_versions_by_title_and_lists_them() {
        let req = r#"{"jsonrpc":"2.0","id":"1","method":"media.search","params":{"query":"arkanoid","systems":["MAME"],"groupBy":"title","maxResults":100}}"#;
        let resp = parse(&dispatch(req));
        let results = resp["result"]["results"].as_array().expect("array");
        assert_eq!(results.len(), 1, "one row per title: {results:?}");
        let count = results[0]["versionCount"].as_u64().expect("count");
        assert!(count > 1);
        let title = results[0]["titleId"].as_i64().expect("title");
        let list = serde_json::json!({
            "jsonrpc": "2.0", "id": "2", "method": "media.search",
            "params": { "titleId": title, "query": "ignored", "maxResults": 100 },
        });
        let resp = parse(&dispatch(&list.to_string()));
        let versions = resp["result"]["results"].as_array().expect("array");
        assert_eq!(versions.len() as u64, count);
        assert!(versions.iter().all(|v| v["name"] == "Arkanoid"));
    }

    #[test]
    fn media_search_limits_results_to_a_path_prefix() {
        let req = r#"{"jsonrpc":"2.0","id":"1","method":"media.search","params":{"pathPrefix":"/mock/games/NES","maxResults":1000}}"#;
        let resp = parse(&dispatch(req));
        let results = resp["result"]["results"].as_array().expect("array");
        assert!(!results.is_empty());
        assert!(results.iter().all(|g| g["path"]
            .as_str()
            .is_some_and(|p| p.starts_with("/mock/games/NES/"))));
        // A sibling that merely shares the prefix's letters is not under it.
        let req = r#"{"jsonrpc":"2.0","id":"1","method":"media.search","params":{"pathPrefix":"/mock/games/NE","maxResults":1000}}"#;
        let resp = parse(&dispatch(req));
        assert!(resp["result"]["results"]
            .as_array()
            .expect("array")
            .is_empty());
    }

    #[test]
    fn decks_name_the_deck_whose_members_are_tagged() {
        let decks = parse(&dispatch(
            r#"{"jsonrpc":"2.0","id":"1","method":"decks","params":{}}"#,
        ));
        let deck = &decks["result"]["decks"][0];
        let id = deck["deckId"].as_str().expect("deck id");
        assert_eq!(deck["name"], "Couch co-op");
        let tags = parse(&dispatch(
            r#"{"jsonrpc":"2.0","id":"2","method":"media.tags","params":{}}"#,
        ));
        let wanted = format!("deck:{id}");
        assert!(tags["result"]["tags"]
            .as_array()
            .expect("array")
            .iter()
            .any(|t| t["type"] == "user" && t["tag"] == wanted.as_str()));
    }

    #[test]
    fn media_search_respects_max_results() {
        let req = r#"{"jsonrpc":"2.0","id":"1","method":"media.search","params":{"systems":[],"maxResults":3}}"#;
        let resp = parse(&dispatch(req));
        let results = resp["result"]["results"].as_array().expect("array");
        assert_eq!(results.len(), 3);
    }

    #[test]
    fn media_search_emits_pagination_envelope() {
        // A page that covers every row reports no next page and no cursor.
        let req = r#"{"jsonrpc":"2.0","id":"1","method":"media.search","params":{"systems":[],"maxResults":1000}}"#;
        let resp = parse(&dispatch(req));
        let results = resp["result"]["results"].as_array().expect("array");
        let pagination = resp["result"]["pagination"]
            .as_object()
            .expect("pagination object");
        assert_eq!(pagination["hasNextPage"], Value::Bool(false));
        assert_eq!(pagination["pageSize"], Value::from(1000));
        assert!(!pagination.contains_key("nextCursor"));
        // Deprecated current-page count, matching real Core. It is not the
        // dataset total and must not be used to stop cursor pagination.
        assert_eq!(resp["result"]["total"], Value::from(results.len()));
    }

    // Favorites uses cursor pagination. Short pages must advertise a next
    // page and return a cursor that resumes where prior page stopped.
    #[test]
    fn media_search_paginates_with_a_resumable_cursor() {
        let first = parse(&dispatch(
            r#"{"jsonrpc":"2.0","id":"1","method":"media.search","params":{"systems":[],"maxResults":5}}"#,
        ));
        let page1 = first["result"]["results"].as_array().expect("array");
        assert_eq!(page1.len(), 5);
        assert_eq!(first["result"]["total"], Value::from(5));
        assert_eq!(
            first["result"]["pagination"]["hasNextPage"],
            Value::Bool(true)
        );
        let cursor = first["result"]["pagination"]["nextCursor"]
            .as_str()
            .expect("cursor");
        // Offset cursor: page two must resume exactly where page one ended,
        // not skip rows or restart inside page one.
        assert_eq!(cursor, "5");

        let second = parse(&dispatch(&format!(
            r#"{{"jsonrpc":"2.0","id":"2","method":"media.search","params":{{"systems":[],"maxResults":5,"cursor":"{cursor}"}}}}"#
        )));
        let page2 = second["result"]["results"].as_array().expect("array");
        assert_eq!(page2.len(), 5);
        // The second page resumes rather than repeating the first.
        assert_ne!(page1[0]["path"], page2[0]["path"]);
    }

    // Favorites are a tag query. Without this the Favorites screen in
    // `just mock-core` lists every game and the feature cannot be exercised.
    #[test]
    fn media_search_filters_by_user_favorite_tag() {
        let req = r#"{"jsonrpc":"2.0","id":"1","method":"media.search","params":{"systems":[],"maxResults":1000,"tags":["user:favorite"]}}"#;
        let resp = parse(&dispatch(req));
        let results = resp["result"]["results"].as_array().expect("array");
        assert!(!results.is_empty(), "some mock games are favorites");

        let unfiltered = parse(&dispatch(
            r#"{"jsonrpc":"2.0","id":"2","method":"media.search","params":{"systems":[],"maxResults":1000}}"#,
        ));
        let all = unfiltered["result"]["results"].as_array().expect("array");
        assert!(
            results.len() < all.len(),
            "the tag filter must narrow the set"
        );

        for game in results {
            let tags = game["tags"].as_array().expect("tags array");
            assert!(
                tags.iter()
                    .any(|tag| tag["type"] == "user" && tag["tag"] == "favorite"),
                "every returned row carries the favorite tag"
            );
        }
    }

    #[test]
    fn media_search_applies_name_sort_before_paging() {
        let req = r#"{"jsonrpc":"2.0","id":"1","method":"media.search","params":{"maxResults":1000,"sort":"name-asc"}}"#;
        let resp = parse(&dispatch(req));
        let results = resp["result"]["results"].as_array().expect("array");
        let names: Vec<String> = results
            .iter()
            .filter_map(|game| game["name"].as_str())
            .map(str::to_lowercase)
            .collect();
        let mut sorted = names.clone();
        sorted.sort();
        assert_eq!(names, sorted);
    }

    // Search rows carry real system metadata rather than bare ids.
    #[test]
    fn media_search_rows_carry_system_name_and_category() {
        let req = r#"{"jsonrpc":"2.0","id":"1","method":"media.search","params":{"systems":["NES"],"maxResults":5}}"#;
        let resp = parse(&dispatch(req));
        let results = resp["result"]["results"].as_array().expect("array");
        let system = &results[0]["system"];
        assert_eq!(system["id"], Value::from("NES"));
        assert_eq!(system["name"], Value::from("Nintendo Entertainment System"));
        assert_eq!(system["category"], Value::from("Console"));
    }

    #[test]
    fn media_browse_emits_media_entries_with_path_and_total() {
        let req =
            r#"{"jsonrpc":"2.0","id":"1","method":"media.browse","params":{"path":"/games"}}"#;
        let resp = parse(&dispatch(req));
        assert_eq!(resp["result"]["path"], Value::from("/games"));
        let entries = resp["result"]["entries"].as_array().expect("array");
        assert!(!entries.is_empty());
        for entry in entries {
            assert_eq!(entry["type"], Value::from("media"));
            assert!(entry["systemId"].is_string());
            assert!(entry["zapScript"].is_string());
            assert!(entry["relativePath"].is_string());
        }
        assert!(resp["result"]["totalFiles"].is_number());
        assert!(resp["result"]["pagination"].is_object());
    }

    #[test]
    fn a_live_browse_lists_folders_then_files_whose_script_launches_their_path() {
        let req = r#"{"jsonrpc":"2.0","id":"1","method":"media.browse","params":{"path":"/media/fat/_RA_Cores","live":true}}"#;
        let resp = parse(&dispatch(req));
        let entries = resp["result"]["entries"].as_array().expect("array");
        assert_eq!(entries[0]["type"], Value::from("directory"));
        let file = entries.last().expect("a file");
        let path = file["path"].as_str().expect("a path");
        assert_eq!(file["zapScript"], Value::from(format!("**launch:{path}")));
        assert!(file.get("systemId").is_none());
    }

    #[test]
    fn a_live_browse_without_a_path_lists_the_roots() {
        let req = r#"{"jsonrpc":"2.0","id":"1","method":"media.browse","params":{"live":true}}"#;
        let resp = parse(&dispatch(req));
        let entries = resp["result"]["entries"].as_array().expect("array");
        let paths: Vec<&str> = entries
            .iter()
            .map(|entry| entry["path"].as_str().expect("a path"))
            .collect();
        assert_eq!(paths, ["/media/fat", "/media/usb0"]);
        assert!(entries.iter().all(|entry| entry["type"] == "root"));
        assert_eq!(entries[0]["name"], "fat");
    }

    #[test]
    fn media_browse_filters_and_pages_favorites() {
        let first = parse(&dispatch(
            r#"{"jsonrpc":"2.0","id":"1","method":"media.browse","params":{"path":"/games","maxResults":2,"tags":["user:favorite"]}}"#,
        ));
        let page1 = first["result"]["entries"].as_array().expect("array");
        assert_eq!(page1.len(), 2);
        assert!(page1
            .iter()
            .all(|entry| entry["tags"].as_array().is_some_and(|tags| tags
                .iter()
                .any(|tag| tag["type"] == "user" && tag["tag"] == "favorite"))));
        assert_eq!(first["result"]["pagination"]["hasNextPage"], true);
        let cursor = first["result"]["pagination"]["nextCursor"]
            .as_str()
            .expect("cursor");
        let second = parse(&dispatch(&format!(
            r#"{{"jsonrpc":"2.0","id":"2","method":"media.browse","params":{{"path":"/games","maxResults":2,"cursor":"{cursor}","tags":["user:favorite"]}}}}"#
        )));
        let page2 = second["result"]["entries"].as_array().expect("array");
        assert!(!page2.is_empty());
        assert_ne!(page1[0]["path"], page2[0]["path"]);
    }

    #[test]
    fn media_browse_root_contents_merges_directories_and_media() {
        let req = r#"{"jsonrpc":"2.0","id":"1","method":"media.browse","params":{"systems":["NES"],"rootView":"contents"}}"#;
        let resp = parse(&dispatch(req));
        assert_eq!(resp["result"]["path"], Value::from(""));
        let entries = resp["result"]["entries"].as_array().expect("array");
        // Virtual root first, then the mock directories, then media --
        // mirrors `browseSystemRootContents`'s ordering in zaparoo-core.
        assert_eq!(entries[0]["type"], Value::from("root"));
        assert!(entries[1..4]
            .iter()
            .all(|entry| entry["type"] == "directory"));
        assert!(entries[4..].iter().all(|entry| entry["type"] == "media"));
        // `totalDirs` counts the merged directories only, excluding the
        // leading virtual root.
        assert_eq!(resp["result"]["totalDirs"], Value::from(3));
        assert!(resp["result"]["totalFiles"].as_u64().unwrap_or(0) > 0);
    }

    #[test]
    fn a_multi_disc_folder_launches_one_disc_and_browses_to_them_all() {
        let root = parse(&dispatch(
            r#"{"jsonrpc":"2.0","id":"1","method":"media.browse","params":{"systems":["SNES"],"rootView":"contents"}}"#,
        ));
        let entries = root["result"]["entries"].as_array().expect("array");
        let folder = entries
            .iter()
            .find(|entry| entry["multiDisc"] == true)
            .expect("multi-disc folder");
        assert_eq!(folder["type"], "directory");
        assert_eq!(folder["tags"][0]["type"], "disc");
        assert!(folder["disambiguatingTags"].is_null());
        assert!(folder["zapScript"]
            .as_str()
            .is_some_and(|s| s.contains("disc:1")));

        let path = folder["path"].as_str().expect("path");
        let discs = parse(&dispatch(&format!(
            r#"{{"jsonrpc":"2.0","id":"2","method":"media.browse","params":{{"systems":["SNES"],"path":"{path}"}}}}"#
        )));
        let discs = discs["result"]["entries"].as_array().expect("array");
        assert_eq!(discs.len(), 2);
        for (index, disc) in discs.iter().enumerate() {
            assert_eq!(disc["type"], "media");
            assert_eq!(disc["tags"][0]["tag"], (index + 1).to_string());
        }
    }

    #[test]
    fn a_multi_disc_game_shares_its_flags_and_is_one_favorite() {
        let folder = "/mock/games/SNES/Disc Game";
        let disc = |n: u8| format!("{folder}/Disc Game (Disc {n}).chd");
        let call = |method: &str, params: Value| {
            parse(&dispatch(
                &serde_json::json!({"jsonrpc": "2.0", "id": "1", "method": method, "params": params})
                    .to_string(),
            ))["result"]
                .clone()
        };
        let update = |path: &str, verb: &str, tag: &str| {
            call(
                "media.tags.update",
                serde_json::json!({"system": "SNES", "path": path, verb: [tag]}),
            )
        };
        let has = |row: &Value, tag: &str| {
            row["tags"]
                .as_array()
                .is_some_and(|tags| tags.iter().any(|entry| entry["tag"] == tag))
        };
        let favorites = || {
            let results = call(
                "media.search",
                serde_json::json!({"systems": ["SNES"], "tags": ["user:favorite"], "maxResults": 1000}),
            );
            results["results"]
                .as_array()
                .expect("array")
                .iter()
                .filter(|row| row["name"] == "Disc Game")
                .cloned()
                .collect::<Vec<_>>()
        };

        assert!(favorites().is_empty());
        update(&disc(2), "add", "user:favorite");
        let found = favorites();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0]["multiDisc"], true);
        assert_eq!(found[0]["path"], disc(1));

        for path in [folder.to_string(), disc(1), disc(2)] {
            let meta = call(
                "media.meta",
                serde_json::json!({"system": "SNES", "path": path}),
            );
            assert!(has(&meta["media"], "favorite"), "{path}");
        }
        let history = call(
            "media.history",
            serde_json::json!({"systems": ["SNES"], "limit": 100, "distinctMedia": true}),
        );
        let played = history["entries"]
            .as_array()
            .expect("array")
            .iter()
            .find(|entry| entry["multiDisc"] == true)
            .expect("a played disc")
            .clone();
        assert_eq!(played["mediaPath"], disc(2));
        assert!(has(&played, "favorite"));

        let similar = call(
            "media.similar",
            serde_json::json!({"system": "SNES", "path": folder}),
        );
        assert!(!similar["results"].as_array().expect("array").is_empty());

        // Grouped by title, the same game on two systems stays two results,
        // and Core marks neither as multi-disc.
        let update_other = |verb: &str| {
            call(
                "media.tags.update",
                serde_json::json!({
                    "system": "NES", "path": "/mock/games/NES/Disc Game", verb: ["user:favorite"],
                }),
            )
        };
        update_other("add");
        let grouped = call(
            "media.search",
            serde_json::json!({
                "systems": ["NES", "SNES"], "tags": ["user:favorite"],
                "groupBy": "title", "maxResults": 1000,
            }),
        );
        let grouped: Vec<&Value> = grouped["results"]
            .as_array()
            .expect("array")
            .iter()
            .filter(|row| row["name"] == "Disc Game")
            .collect();
        assert_eq!(grouped.len(), 2);
        assert!(grouped
            .iter()
            .all(|row| row["versionCount"] == 1 && row.get("multiDisc").is_none()));
        update_other("remove");

        update(folder, "remove", "user:favorite");
        assert!(favorites().is_empty());
    }

    #[test]
    fn a_hidden_folder_leaves_the_listing_until_hidden_entries_are_asked_for() {
        // GBA is this test's own system: the hidden set is process state.
        let browse = |extra: &str| {
            parse(&dispatch(&format!(
                r#"{{"jsonrpc":"2.0","id":"1","method":"media.browse","params":{{"systems":["GBA"],"rootView":"contents"{extra}}}}}"#
            )))
        };
        let update = |verb: &str| {
            parse(&dispatch(&format!(
                r#"{{"jsonrpc":"2.0","id":"1","method":"media.tags.update","params":{{"system":"GBA","path":"/mock/games/GBA/Extras","{verb}":["user:hidden"]}}}}"#
            )))
        };
        let extras = |resp: &Value| {
            resp["result"]["entries"]
                .as_array()
                .expect("array")
                .iter()
                .find(|entry| entry["name"] == "Extras")
                .cloned()
        };

        assert_eq!(update("add")["result"]["tags"][0]["tag"], "hidden");
        let listed = browse("");
        assert!(extras(&listed).is_none());
        assert_eq!(listed["result"]["totalDirs"], Value::from(2));
        let shown = extras(&browse(r#","includeHidden":true"#)).expect("hidden folder");
        assert_eq!(shown["tags"][0]["tag"], "hidden");

        // Its own path still lists what is inside it, untagged.
        let inside = parse(&dispatch(
            r#"{"jsonrpc":"2.0","id":"1","method":"media.browse","params":{"systems":["GBA"],"path":"/mock/games/GBA/Extras"}}"#,
        ));
        let games = inside["result"]["entries"].as_array().expect("array");
        assert!(!games.is_empty());
        assert!(games.iter().all(|game| !game["tags"]
            .as_array()
            .is_some_and(|tags| tags.iter().any(|tag| tag["tag"] == "hidden"))));

        assert!(update("remove")["result"]["tags"]
            .as_array()
            .is_some_and(Vec::is_empty));
        assert!(extras(&browse("")).is_some());
    }

    #[test]
    fn a_game_hidden_from_a_listing_leaves_the_search() {
        // NDS is this test's own system: the hidden set is process state.
        let listed = parse(&dispatch(
            r#"{"jsonrpc":"2.0","id":"1","method":"media.browse","params":{"systems":["NDS"],"rootView":"contents"}}"#,
        ));
        let game = listed["result"]["entries"]
            .as_array()
            .expect("array")
            .iter()
            .find(|entry| entry["type"] == "media")
            .expect("a game")
            .clone();
        let path = game["path"].as_str().expect("path");
        let found = |extra: &str| {
            parse(&dispatch(&format!(
                r#"{{"jsonrpc":"2.0","id":"1","method":"media.search","params":{{"systems":["NDS"],"maxResults":1000{extra}}}}}"#
            )))["result"]["results"]
                .as_array()
                .expect("array")
                .iter()
                .any(|result| result["path"] == path)
        };
        assert!(found(""), "search and browse name the game by one path");
        dispatch(&format!(
            r#"{{"jsonrpc":"2.0","id":"1","method":"media.tags.update","params":{{"system":"NDS","path":"{path}","add":["user:hidden"]}}}}"#
        ));
        assert!(!found(""));
        assert!(found(r#","includeHidden":true"#));
    }

    #[test]
    fn media_browse_without_root_view_returns_route_roots() {
        let req =
            r#"{"jsonrpc":"2.0","id":"1","method":"media.browse","params":{"systems":["NES"]}}"#;
        let resp = parse(&dispatch(req));
        let entries = resp["result"]["entries"].as_array().expect("array");
        assert!(entries.iter().all(|entry| entry["type"] == "root"));
        assert_eq!(resp["result"]["totalFiles"], Value::from(0));
        assert_eq!(resp["result"]["totalDirs"], Value::from(0));
        assert!(resp["result"]["pagination"].is_null());
    }

    #[test]
    fn media_browse_index_matches_favorite_scope() {
        let req = r#"{"jsonrpc":"2.0","id":"1","method":"media.browse.index","params":{"path":"/games","tags":["user:favorite"]}}"#;
        let resp = parse(&dispatch(req));
        let groups = resp["result"]["groups"].as_array().expect("array");
        let indexed: u64 = groups
            .iter()
            .filter_map(|group| group["count"].as_u64())
            .sum();
        let browse = parse(&dispatch(
            r#"{"jsonrpc":"2.0","id":"2","method":"media.browse","params":{"path":"/games","maxResults":1000,"tags":["user:favorite"]}}"#,
        ));
        assert_eq!(
            indexed,
            browse["result"]["totalFiles"].as_u64().unwrap_or(0)
        );
    }

    #[test]
    fn media_tags_lists_counted_tags_scoped_to_systems() {
        let all = parse(&dispatch(
            r#"{"jsonrpc":"2.0","id":"1","method":"media.tags"}"#,
        ));
        let all_tags = all["result"]["tags"].as_array().expect("array");
        for tag_type in ["genre", "year", "players", "developer", "user"] {
            assert!(
                all_tags.iter().any(|t| t["type"] == tag_type),
                "missing {tag_type}"
            );
        }
        assert!(all_tags
            .iter()
            .all(|t| t["count"].as_u64().unwrap_or(0) > 0));
        let nes = parse(&dispatch(
            r#"{"jsonrpc":"2.0","id":"2","method":"media.tags","params":{"systems":["NES"]}}"#,
        ));
        let nes_total: u64 = nes["result"]["tags"]
            .as_array()
            .expect("array")
            .iter()
            .filter(|t| t["type"] == "genre")
            .filter_map(|t| t["count"].as_u64())
            .sum();
        // One genre per game, so the genre counts add up to the NES games.
        assert_eq!(nes_total, 5);
    }

    #[test]
    fn scoped_media_tags_count_the_matching_games_and_the_untagged() {
        // Every call counts hidden games too, so a test hiding a favorite
        // at the same time cannot change these totals.
        let req = |params: &str| {
            parse(&dispatch(&format!(
                r#"{{"jsonrpc":"2.0","id":"1","method":"media.tags","params":{params}}}"#
            )))
        };
        let search_total = |params: &str| -> usize {
            let resp = parse(&dispatch(&format!(
                r#"{{"jsonrpc":"2.0","id":"1","method":"media.search","params":{params}}}"#
            )));
            resp["result"]["results"].as_array().expect("results").len()
        };
        let scoped =
            req(r#"{"tags":["user:favorite"],"types":["publisher"],"includeHidden":true}"#);
        let tags = scoped["result"]["tags"].as_array().expect("tags");
        assert!(!tags.is_empty());
        assert!(tags.iter().all(|t| t["type"] == "publisher"));
        let counted: u64 = tags.iter().filter_map(|t| t["count"].as_u64()).sum();
        let unknown = scoped["result"]["untagged"]["publisher"]
            .as_u64()
            .expect("untagged count");
        assert!(unknown > 0);
        // One publisher per game at most, so the groups and Unknown cover
        // every favorite exactly once.
        let favorites =
            search_total(r#"{"tags":["user:favorite"],"maxResults":1000,"includeHidden":true}"#);
        assert_eq!(usize::try_from(counted + unknown).ok(), Some(favorites));
        let unknown_games = search_total(
            r#"{"tags":["user:favorite"],"untagged":["publisher"],"maxResults":1000,"includeHidden":true}"#,
        );
        assert_eq!(u64::try_from(unknown_games).ok(), Some(unknown));
    }

    #[test]
    fn scoped_media_tags_roll_nested_genres_up_once_per_game() {
        let req = |params: &str| {
            parse(&dispatch(&format!(
                r#"{{"jsonrpc":"2.0","id":"1","method":"media.tags","params":{params}}}"#
            )))
        };
        let flat = req(r#"{"tags":["user:favorite"],"types":["genre"],"includeHidden":true}"#);
        let rolled = req(
            r#"{"tags":["user:favorite"],"types":["genre"],"rollup":true,"includeHidden":true}"#,
        );
        let count = |resp: &Value, value: &str| {
            resp["result"]["tags"]
                .as_array()
                .expect("tags")
                .iter()
                .find(|t| t["tag"] == value)
                .and_then(|t| t["count"].as_u64())
                .unwrap_or(0)
        };
        assert_eq!(
            count(&rolled, "action"),
            count(&flat, "action") + count(&flat, "action:platformer")
        );
        assert_eq!(count(&rolled, "action:platformer"), 0);
        let unscoped = req(r#"{"rollup":true}"#);
        assert!(unscoped["error"].is_object(), "{unscoped}");
    }

    #[test]
    fn media_browse_filters_on_genre_and_year_together() {
        let genre = parse(&dispatch(
            r#"{"jsonrpc":"2.0","id":"1","method":"media.browse","params":{"path":"/games","maxResults":1000,"tags":["genre:rpg"]}}"#,
        ));
        let rpg = genre["result"]["totalFiles"].as_u64().expect("count");
        assert!(rpg > 0);
        let both = parse(&dispatch(
            r#"{"jsonrpc":"2.0","id":"2","method":"media.browse","params":{"path":"/games","maxResults":1000,"tags":["genre:rpg","year:1985"]}}"#,
        ));
        assert!(both["result"]["totalFiles"].as_u64().expect("count") < rpg);
    }

    #[test]
    fn media_browse_reads_any_of_per_type_and_exclusions() {
        let total = |tags: &str| -> u64 {
            let req = format!(
                r#"{{"jsonrpc":"2.0","id":"1","method":"media.browse","params":{{"path":"/games","maxResults":1000,"tags":{tags}}}}}"#
            );
            parse(&dispatch(&req))["result"]["totalFiles"]
                .as_u64()
                .expect("count")
        };
        let rpg = total(r#"["genre:rpg"]"#);
        let action = total(r#"["genre:action"]"#);
        assert!(rpg > 0 && action > 0);
        // One genre per game: either genre is both counts together.
        assert_eq!(total(r#"["~genre:rpg","~genre:action"]"#), rpg + action);
        // Another type's alternatives narrow it, not widen it.
        assert!(
            total(r#"["~genre:rpg","~genre:action","~year:1985","~year:1986"]"#) < rpg + action
        );
        assert_eq!(total(r#"["genre:rpg","-genre:rpg"]"#), 0);
    }

    #[test]
    fn portable_identifiers_ride_on_every_media_shape() {
        let search = parse(&dispatch(
            r#"{"jsonrpc":"2.0","id":"1","method":"media.search","params":{"systems":["NES"],"maxResults":1}}"#,
        ));
        let row = &search["result"]["results"][0];
        let relative = row["relativePath"].as_str().expect("relativePath");
        assert!(relative.starts_with("NES/"), "{relative}");

        let history = parse(&dispatch(
            r#"{"jsonrpc":"2.0","id":"2","method":"media.history","params":{"limit":1}}"#,
        ));
        let entry = &history["result"]["entries"][0];
        assert!(entry["relativePath"].is_string());
        assert!(entry["zapScript"].is_string());

        let latest = parse(&dispatch(
            r#"{"jsonrpc":"2.0","id":"3","method":"media.history.latest"}"#,
        ));
        assert!(latest["result"]["entry"]["relativePath"].is_string());

        // media.meta answers a relative reference with the canonical path.
        let meta = parse(&dispatch(
            r#"{"jsonrpc":"2.0","id":"4","method":"media.meta","params":{"system":"NES","path":"NES/smb.nes"}}"#,
        ));
        assert_eq!(meta["result"]["media"]["path"], "/mock/games/NES/smb.nes");
        assert_eq!(meta["result"]["media"]["relativePath"], "NES/smb.nes");
        assert_eq!(meta["result"]["media"]["zapScript"], "@NES/smb.nes");
    }

    #[test]
    fn media_browse_resolves_a_relative_folder_and_reports_its_own_relative_path() {
        let resp = parse(&dispatch(
            r#"{"jsonrpc":"2.0","id":"1","method":"media.browse","params":{"path":"NES/Favorites","systems":["NES"]}}"#,
        ));
        assert_eq!(resp["result"]["path"], "/mock/games/NES/Favorites");
        assert_eq!(resp["result"]["relativePath"], "NES/Favorites");

        let roots = parse(&dispatch(
            r#"{"jsonrpc":"2.0","id":"2","method":"media.browse","params":{"systems":["NES"]}}"#,
        ));
        assert_eq!(roots["result"]["entries"][0]["relativePath"], "NES");

        let contents = parse(&dispatch(
            r#"{"jsonrpc":"2.0","id":"3","method":"media.browse","params":{"systems":["NES"],"rootView":"contents"}}"#,
        ));
        let dirs: Vec<&Value> = contents["result"]["entries"]
            .as_array()
            .expect("entries")
            .iter()
            .filter(|entry| entry["type"] == "directory")
            .collect();
        assert_eq!(dirs[0]["relativePath"], "NES/Favorites");
    }

    #[test]
    fn media_lookup_matches_a_name_within_its_system_or_answers_null() {
        let found = parse(&dispatch(
            r#"{"jsonrpc":"2.0","id":"1","method":"media.lookup","params":{"system":"NES","name":"super mario bros."}}"#,
        ));
        assert_eq!(found["result"]["match"]["path"], "/mock/games/NES/smb.nes");
        assert_eq!(found["result"]["match"]["relativePath"], "NES/smb.nes");

        let missing = parse(&dispatch(
            r#"{"jsonrpc":"2.0","id":"2","method":"media.lookup","params":{"system":"SNES","name":"Super Mario Bros."}}"#,
        ));
        assert!(missing["result"]["match"].is_null());
    }

    #[test]
    fn media_meta_preserves_batch_order() {
        let req = r#"{"jsonrpc":"2.0","id":"1","method":"media.meta","params":{"items":[{"system":"NES","path":"/games/first.nes"},{"mediaId":9000}]}}"#;
        let resp = parse(&dispatch(req));
        let items = resp["result"]["items"].as_array().expect("items");
        assert_eq!(items.len(), 2);
        assert_eq!(items[0]["media"]["path"], "/games/first.nes");
        assert_eq!(items[0]["media"]["title"]["system"]["id"], "NES");
        assert_eq!(items[1]["media"]["path"], "/mock/media/9000");
    }

    #[test]
    fn media_meta_update_sets_and_media_meta_reflects_the_override() {
        let update = r#"{"jsonrpc":"2.0","id":"1","method":"media.meta.update","params":{"system":"SNES","path":"/games/set.sfc","media":{"launcherOverride":"snes9x"}}}"#;
        let resp = parse(&dispatch(update));
        assert_eq!(resp["result"]["media"]["launcherOverride"], "snes9x");

        let read = r#"{"jsonrpc":"2.0","id":"2","method":"media.meta","params":{"system":"SNES","path":"/games/set.sfc"}}"#;
        let resp = parse(&dispatch(read));
        assert_eq!(resp["result"]["media"]["launcherOverride"], "snes9x");
    }

    #[test]
    fn media_meta_names_the_launcher_the_settings_choose() {
        let send = |method: &str, params: &str| {
            parse(&dispatch(&format!(
                r#"{{"jsonrpc":"2.0","id":"1","method":"{method}","params":{params}}}"#
            )))
        };
        let default = |system: &str| {
            let params =
                format!(r#"{{"system":"{system}","path":"/games/a.bin","includeLauncher":true}}"#);
            send("media.meta", &params)["result"]["media"]["defaultLauncher"].clone()
        };
        assert_eq!(default("SNES")["id"], "snes9x", "the system's default");
        assert_eq!(default("SNES")["runs"]["file"], "snes9x_libretro.so");
        assert_eq!(default("NES")["id"], "nestopia");

        send(
            "settings.update",
            r#"{"launcherPreference":["DB9","RetroAchievements"]}"#,
        );
        assert_eq!(default("NES")["id"], "RANES", "DB9 is not installed");
        assert_eq!(default("SNES")["id"], "snes9x", "a default comes first");
        let launchers = send("launchers", "{}")["result"]["launchers"].clone();
        let preferred: Vec<&str> = launchers
            .as_array()
            .expect("array")
            .iter()
            .filter(|l| l["preferred"] == true)
            .filter_map(|l| l["id"].as_str())
            .collect();
        assert_eq!(preferred, ["RANES", "RASNES", "RAMegaDrive"]);

        send("settings.update", r#"{"launcherPreference":[]}"#);
        assert_eq!(default("NES")["id"], "nestopia");
    }

    #[test]
    fn media_meta_update_clear_removes_the_override() {
        let set = r#"{"jsonrpc":"2.0","id":"1","method":"media.meta.update","params":{"system":"SNES","path":"/games/clear.sfc","media":{"launcherOverride":"snes9x"}}}"#;
        dispatch(set);

        let clear = r#"{"jsonrpc":"2.0","id":"2","method":"media.meta.update","params":{"system":"SNES","path":"/games/clear.sfc","media":{"launcherOverride":null}}}"#;
        let resp = parse(&dispatch(clear));
        assert!(resp["result"]["media"]["launcherOverride"].is_null());
    }

    #[test]
    fn media_meta_update_keeps_edited_details_until_they_are_reset() {
        let game = json!({"system": "SNES", "path": "/mock/games/SNES/Edited.sfc"});
        let with = |media: Value| {
            let mut params = game.clone();
            params["media"] = media;
            crate::fixtures::media_meta_update_response(&params).expect("edit accepted")
        };
        let edited = with(json!({
            "name": "My name",
            "tags": {"year": ["1999"], "developer": []},
            "images": {"boxart": {"kind": "browse", "root": "sd", "path": "a.png"}}
        }));
        let title = &edited["media"]["title"];
        assert_eq!(title["name"], "My name");
        assert_eq!(title["tags"], json!([{"type": "year", "tag": "1999"}]));
        assert_eq!(
            title["userEdited"],
            json!(["name", "tags.developer", "tags.year"])
        );
        assert_eq!(edited["media"]["userEdited"], json!(["images.boxart"]));

        let reset = with(json!({
            "name": null, "tags": {"year": null, "developer": null}, "images": {"boxart": null}
        }));
        assert_eq!(reset["media"]["title"]["name"], "Edited");
        assert_eq!(reset["media"]["title"]["tags"][0]["tag"], "1994");
        assert_eq!(reset["media"].get("userEdited"), None);
    }

    #[test]
    fn an_edited_game_reads_the_same_from_every_list() {
        use crate::fixtures;
        let played = fixtures::media_history_top_response(&json!({}));
        let game = played["entries"][0].clone();
        let (id, system) = (&game["mediaId"], &game["systemId"]);
        let path = &game["mediaPath"];
        let edit = |media: Value| {
            fixtures::media_meta_update_response(&json!({ "mediaId": id, "media": media }))
                .expect("edit accepted")
        };
        let image = |kind: &str| {
            fixtures::media_image_response(
                &json!({ "system": system, "path": path, "imageTypes": [kind], "maxSize": 64 }),
            )
            .expect("image")["data"]
                .clone()
        };
        let row = |tags: Value| {
            fixtures::media_search_response(&json!({
                "systems": [system], "tags": tags, "maxResults": 1000
            }))
            .expect("search")["results"]
                .as_array()
                .expect("results")
                .iter()
                .find(|row| row["path"] == *path)
                .cloned()
        };
        let before = row(json!([])).expect("the game is listed");
        let art = image("boxart");

        edit(json!({
            "name": "My name",
            "tags": {"developer": ["Tose"]},
            "images": {"boxart": {"kind": "browse", "root": crate::files::ROOT_ID, "path": "arcade.png"}}
        }));
        let by_path = fixtures::media_meta_response(&json!({ "system": system, "path": path }));
        assert_eq!(by_path["media"]["title"]["name"], "My name");
        let listed = row(json!(["developer:Tose"])).expect("found by its new developer");
        assert_eq!(listed["name"], "My name");
        assert_eq!(
            fixtures::media_history_top_response(&json!({}))["entries"][0]["mediaName"],
            "My name"
        );
        assert_ne!(image("boxart"), art, "the picked image is served");
        assert_eq!(image("screenshot"), art, "the other kinds are as they were");

        edit(json!({
            "name": null, "tags": {"developer": null}, "images": {"boxart": null}
        }));
        assert_eq!(row(json!([])), Some(before));
        assert_eq!(image("boxart"), art);
    }

    #[test]
    fn media_meta_update_rejects_unknown_launcher() {
        let update = r#"{"jsonrpc":"2.0","id":"1","method":"media.meta.update","params":{"system":"SNES","path":"/games/unknown.sfc","media":{"launcherOverride":"not-a-real-launcher"}}}"#;
        let resp = parse(&dispatch(update));
        assert_eq!(resp["error"]["code"], -32000);
        assert!(resp["error"]["message"]
            .as_str()
            .expect("message")
            .contains("launcher not found"));
    }

    #[test]
    fn media_meta_update_rejects_launcher_from_a_different_system() {
        // "nestopia" is a real fixture launcher, but it's registered for
        // NES, not SNES.
        let update = r#"{"jsonrpc":"2.0","id":"1","method":"media.meta.update","params":{"system":"SNES","path":"/games/wrong-system.sfc","media":{"launcherOverride":"nestopia"}}}"#;
        let resp = parse(&dispatch(update));
        assert_eq!(resp["error"]["code"], -32000);
        assert!(resp["error"]["message"]
            .as_str()
            .expect("message")
            .contains("launcher not found"));
    }

    #[tokio::test]
    async fn run_accepts_any_text_and_returns_null() {
        let req =
            r#"{"jsonrpc":"2.0","id":"1","method":"run","params":{"text":"**launch.system:nes"}}"#;
        let resp = parse(&dispatch(req));
        assert!(resp["result"].is_null());
    }

    #[tokio::test]
    async fn a_background_playlist_plays_shuffles_and_stops() {
        let play = serde_json::json!({
            "jsonrpc": "2.0", "id": "1", "method": "run",
            "params": { "text": "**playlist.play:{\"id\":\"/m\",\"name\":\"m\",\"items\":[{\"name\":\"A\",\"zapscript\":\"/m/a.mp3\"},{\"name\":\"B\",\"zapscript\":\"/m/b^,c.mp3\"}]}?slot=background&repeat=all&start=2" },
        });
        assert!(parse(&dispatch(&play.to_string()))["result"].is_null());
        let active = parse(&dispatch(
            r#"{"jsonrpc":"2.0","id":"2","method":"media.active","params":{"slot":"background"}}"#,
        ));
        assert_eq!(active["result"]["mediaPath"], "/m/b,c.mp3");
        assert_eq!(active["result"]["slot"], "background");
        let shuffle = parse(&dispatch(
            r#"{"jsonrpc":"2.0","id":"3","method":"playlists.update","params":{"slot":"background","shuffle":true}}"#,
        ));
        assert!(shuffle["result"].is_null());
        let media = parse(&dispatch(
            r#"{"jsonrpc":"2.0","id":"4","method":"media","params":{}}"#,
        ));
        assert_eq!(media["result"]["playlists"][0]["shuffle"], true);
        assert_eq!(media["result"]["playlists"][0]["repeat"], "all");
        let stop = parse(&dispatch(
            r#"{"jsonrpc":"2.0","id":"5","method":"run","params":{"text":"**playlist.stop?slot=background"}}"#,
        ));
        assert!(stop["result"].is_null());
        let idle = parse(&dispatch(
            r#"{"jsonrpc":"2.0","id":"6","method":"media.active","params":{"slot":"background"}}"#,
        ));
        assert!(idle["result"].is_null());
    }

    #[tokio::test]
    async fn media_levels_subscribe_answers_null() {
        for enabled in [true, false] {
            let req = serde_json::json!({
                "jsonrpc": "2.0", "id": "1", "method": "media.levels.subscribe",
                "params": { "enabled": enabled },
            });
            let resp = parse(&dispatch(&req.to_string()));
            assert!(resp["error"].is_null());
            assert!(resp["result"].is_null());
        }
    }

    #[test]
    fn readers_write_accepts_text_and_returns_null() {
        let req = r#"{"jsonrpc":"2.0","id":"1","method":"readers.write","params":{"text":"**launch.system:nes"}}"#;
        let resp = parse(&dispatch(req));
        assert!(resp["result"].is_null());
    }

    #[test]
    fn parse_error_returns_null_id() {
        let resp = parse(&dispatch("this is not json"));
        assert_eq!(resp["id"], Value::Null);
        assert_eq!(resp["error"]["code"], -32700);
    }

    #[test]
    fn media_history_top_ranks_by_play_time_and_honors_limit_and_systems() {
        let req =
            r#"{"jsonrpc":"2.0","id":"1","method":"media.history.top","params":{"limit":100}}"#;
        let resp = parse(&dispatch(req));
        let entries = resp["result"]["entries"].as_array().expect("array");
        assert!(entries.len() > 3);
        let times: Vec<u64> = entries
            .iter()
            .map(|e| e["totalPlayTime"].as_u64().expect("time"))
            .collect();
        assert!(times.windows(2).all(|w| w[0] > w[1]), "ranked, no ties");
        assert!(times.contains(&40), "a game under a minute");
        for entry in entries {
            assert!(entry["mediaPath"].is_string());
            assert!(entry["systemName"].is_string());
            assert!(entry["tags"].is_array());
        }
        let limited =
            r#"{"jsonrpc":"2.0","id":"2","method":"media.history.top","params":{"limit":2}}"#;
        let limited = parse(&dispatch(limited));
        assert_eq!(
            limited["result"]["entries"]
                .as_array()
                .expect("array")
                .len(),
            2
        );
        let system = entries[0]["systemId"].as_str().expect("system");
        let filtered = format!(
            r#"{{"jsonrpc":"2.0","id":"3","method":"media.history.top","params":{{"systems":["{system}"]}}}}"#
        );
        let filtered = parse(&dispatch(&filtered));
        let filtered = filtered["result"]["entries"].as_array().expect("array");
        assert!(!filtered.is_empty());
        assert!(filtered.iter().all(|e| e["systemId"] == system));
    }

    #[test]
    fn media_artwork_random_honors_limit_exclusions_and_types() {
        let req = r#"{"jsonrpc":"2.0","id":"1","method":"media.artwork.random","params":{"imageTypes":["screenshot","boxart"],"limit":5}}"#;
        let resp = parse(&dispatch(req));
        let items = resp["result"]["items"].as_array().expect("array");
        assert_eq!(items.len(), 5);
        for item in items {
            assert!(item["mediaId"].is_i64());
            assert!(item["system"]["id"].is_string());
            assert!(item["name"].is_string());
            assert!(item["path"].is_string());
            assert_eq!(
                item["imageTypes"],
                serde_json::json!(["screenshot", "boxart"])
            );
        }
        let ids: Vec<i64> = items
            .iter()
            .map(|i| i["mediaId"].as_i64().unwrap())
            .collect();
        let excluded = format!(
            r#"{{"jsonrpc":"2.0","id":"2","method":"media.artwork.random","params":{{"imageTypes":["boxart"],"limit":50,"excludeIds":{ids:?}}}}}"#
        );
        let resp = parse(&dispatch(&excluded));
        let items = resp["result"]["items"].as_array().expect("array");
        assert!(!items.is_empty());
        assert!(items
            .iter()
            .all(|i| !ids.contains(&i["mediaId"].as_i64().unwrap())));

        let none = r#"{"jsonrpc":"2.0","id":"3","method":"media.artwork.random","params":{"imageTypes":[]}}"#;
        assert!(parse(&dispatch(none))["error"].is_object());
        let bad = r#"{"jsonrpc":"2.0","id":"4","method":"media.artwork.random","params":{"imageTypes":["poster"]}}"#;
        assert!(parse(&dispatch(bad))["error"].is_object());
    }

    #[test]
    fn media_history_returns_cursor_pages() {
        let first_req = r#"{"jsonrpc":"2.0","id":"1","method":"media.history","params":{"limit":5,"distinctMedia":true}}"#;
        let first = parse(&dispatch(first_req));
        let first_entries = first["result"]["entries"].as_array().expect("array");
        assert_eq!(first_entries.len(), 5);
        for entry in first_entries {
            assert!(entry["mediaName"].is_string());
            assert!(entry["mediaPath"].is_string());
            assert!(entry["systemId"].is_string());
            assert!(entry["systemName"].is_string());
            assert!(entry["launcherId"].is_string());
            assert!(entry["hasCover"].is_boolean());
        }
        let pagination = first["result"]["pagination"]
            .as_object()
            .expect("pagination object");
        assert_eq!(pagination["hasNextPage"], Value::Bool(true));
        assert_eq!(pagination["nextCursor"], Value::String("5".into()));

        let next_req = r#"{"jsonrpc":"2.0","id":"2","method":"media.history","params":{"limit":5,"cursor":"5","distinctMedia":true}}"#;
        let next = parse(&dispatch(next_req));
        let next_entries = next["result"]["entries"].as_array().expect("array");
        assert!(!next_entries.is_empty());
        let first_paths = first_entries
            .iter()
            .map(|entry| entry["mediaPath"].as_str().expect("first path"))
            .collect::<std::collections::HashSet<_>>();
        assert!(next_entries.iter().all(|entry| {
            !first_paths.contains(entry["mediaPath"].as_str().expect("next path"))
        }));
    }

    #[test]
    fn media_history_honors_distinct_media_before_paging() {
        let repeated_req = r#"{"jsonrpc":"2.0","id":"1","method":"media.history","params":{"limit":2,"distinctMedia":false}}"#;
        let repeated = parse(&dispatch(repeated_req));
        let repeated_entries = repeated["result"]["entries"].as_array().expect("array");
        assert_eq!(
            repeated_entries[0]["mediaPath"],
            repeated_entries[1]["mediaPath"]
        );

        let distinct_req = r#"{"jsonrpc":"2.0","id":"2","method":"media.history","params":{"limit":2,"distinctMedia":true}}"#;
        let distinct = parse(&dispatch(distinct_req));
        let distinct_entries = distinct["result"]["entries"].as_array().expect("array");
        assert_ne!(
            distinct_entries[0]["mediaPath"],
            distinct_entries[1]["mediaPath"]
        );
    }

    #[test]
    fn media_history_latest_returns_latest_entry() {
        let req = r#"{"jsonrpc":"2.0","id":"1","method":"media.history.latest"}"#;
        let resp = parse(&dispatch(req));
        let entry = resp["result"]["entry"].as_object().expect("entry object");
        assert!(entry["mediaName"].is_string());
        assert!(entry["mediaPath"].is_string());
        assert!(entry["systemId"].is_string());
        assert!(entry["systemName"].is_string());
        assert!(entry["launcherId"].is_string());
        assert!(entry["startedAt"].is_string());
    }

    #[test]
    fn media_history_omits_pagination_when_no_entries() {
        let req = r#"{"jsonrpc":"2.0","id":"1","method":"media.history","params":{"systems":["DoesNotExist"]}}"#;
        let resp = parse(&dispatch(req));
        let entries = resp["result"]["entries"].as_array().expect("array");
        assert!(entries.is_empty());
        assert!(resp["result"].get("pagination").is_none());
    }

    // The media.generate/media.scrape sequence tests below read
    // `media_state`, which unit tests keep per test thread, so they stay
    // independent under a plain `cargo test` as well as nextest. Mark new
    // stateful tests `#[tokio::test]` (media.generate/media.scrape call
    // `tokio::spawn`, which panics outside a runtime).

    #[test]
    fn media_returns_seed_response_shape() {
        let req = r#"{"jsonrpc":"2.0","id":"1","method":"media","params":{}}"#;
        let resp = parse(&dispatch(req));
        let database = resp["result"]["database"].as_object().expect("object");
        for key in [
            "exists",
            "indexing",
            "optimizing",
            "paused",
            "totalSteps",
            "currentStep",
            "currentStepDisplay",
            "totalFiles",
            "totalMedia",
        ] {
            assert!(database.contains_key(key), "missing {key}");
        }
        assert!(resp["result"]["active"]
            .as_array()
            .expect("array")
            .is_empty());
    }

    #[tokio::test]
    async fn media_generate_starts_indexing() {
        let notifier = Notifier::noop();
        let req = r#"{"jsonrpc":"2.0","id":"1","method":"media.generate","params":{}}"#;
        let resp = parse(&dispatch_with_notifier(req, &notifier));
        assert!(resp["result"].is_null());
        assert!(resp["error"].is_null());

        let seed_req = r#"{"jsonrpc":"2.0","id":"2","method":"media","params":{}}"#;
        let seed = parse(&dispatch_with_notifier(seed_req, &notifier));
        assert_eq!(seed["result"]["database"]["indexing"], Value::Bool(true));
    }

    #[tokio::test]
    async fn media_generate_cancel_without_running_index_returns_domain_error() {
        let notifier = Notifier::noop();
        let req = r#"{"jsonrpc":"2.0","id":"1","method":"media.generate.cancel","params":{}}"#;
        let resp = parse(&dispatch_with_notifier(req, &notifier));
        assert!(resp["result"].is_null());
        assert_eq!(resp["error"]["code"], -32000);
    }

    #[tokio::test]
    async fn media_scrape_starts_scraping() {
        let notifier = Notifier::noop();
        let req = r#"{"jsonrpc":"2.0","id":"1","method":"media.scrape","params":{"force":false}}"#;
        let resp = parse(&dispatch_with_notifier(req, &notifier));
        assert!(resp["result"].is_null());
        assert!(resp["error"].is_null());

        let status_req = r#"{"jsonrpc":"2.0","id":"2","method":"media.scrape.status","params":{}}"#;
        let status = parse(&dispatch_with_notifier(status_req, &notifier));
        assert_eq!(status["result"]["scraping"], Value::Bool(true));
        assert!(status["result"]["currentSystem"].is_object());
    }

    #[tokio::test]
    async fn media_scrape_takes_one_scope_form_and_never_beside_systems() {
        let notifier = Notifier::noop();
        let scoped = |params: &str| {
            let req = format!(
                r#"{{"jsonrpc":"2.0","id":"1","method":"media.scrape","params":{params}}}"#
            );
            parse(&dispatch_with_notifier(&req, &notifier))
        };
        let by_id = scoped(r#"{"scraperId":"mock","scope":{"mediaId":42}}"#);
        assert!(by_id["error"].is_null());
        let by_file =
            scoped(r#"{"scraperId":"mock","scope":{"file":{"system":"SNES","path":"/g.sfc"}}}"#);
        assert!(by_file["error"].is_null());

        // Core refuses a scope beside systems, an empty list included.
        let mixed = scoped(r#"{"scraperId":"mock","systems":[],"scope":{"mediaId":42}}"#);
        assert_eq!(mixed["error"]["code"], -32000);
        let two_forms = scoped(
            r#"{"scraperId":"mock","scope":{"mediaId":42,"file":{"system":"SNES","path":"/g.sfc"}}}"#,
        );
        assert_eq!(two_forms["error"]["code"], -32000);
        // A form has to carry its identity, and nothing rides beside it.
        for malformed in [
            r#"{"scraperId":"mock","scope":{}}"#,
            r#"{"scraperId":"mock","scope":{"file":{}}}"#,
            r#"{"scraperId":"mock","scope":{"file":{"system":"SNES","path":""}}}"#,
            r#"{"scraperId":"mock","scope":{"mediaId":0}}"#,
            r#"{"scraperId":"mock","scope":{"mediaId":"42"}}"#,
            r#"{"scraperId":"mock","scope":{"mediaId":42,"unknown":true}}"#,
            r#"{"scraperId":"mock","scope":{"unknown":true}}"#,
        ] {
            assert_eq!(scoped(malformed)["error"]["code"], -32000, "{malformed}");
        }
    }

    #[tokio::test]
    async fn media_scrape_cancel_without_running_scrape_returns_domain_error() {
        let notifier = Notifier::noop();
        let req = r#"{"jsonrpc":"2.0","id":"1","method":"media.scrape.cancel","params":{}}"#;
        let resp = parse(&dispatch_with_notifier(req, &notifier));
        assert!(resp["result"].is_null());
        assert_eq!(resp["error"]["code"], -32000);
    }

    #[test]
    fn media_asset_serves_a_pdf_manual_in_chunks() {
        use base64::Engine as _;
        let mut bytes = Vec::new();
        let mut offset = 0u64;
        let mut etag = String::new();
        loop {
            let req = format!(
                r#"{{"jsonrpc":"2.0","id":"1","method":"media.asset","params":{{"system":"SNES","path":"/games/manual.sfc","assetType":"manual","offset":{offset},"length":1024,"etag":"{etag}"}}}}"#
            );
            let resp = parse(&dispatch(&req));
            let result = &resp["result"];
            assert_eq!(result["contentType"], "application/pdf");
            bytes.extend(
                base64::engine::general_purpose::STANDARD
                    .decode(result["data"].as_str().expect("data"))
                    .expect("valid base64"),
            );
            if result["complete"].as_bool().expect("complete") {
                assert_eq!(bytes.len() as u64, result["size"].as_u64().expect("size"));
                break;
            }
            offset = result["nextOffset"].as_u64().expect("next offset");
            etag = result["etag"].as_str().expect("etag").to_string();
        }
        assert!(bytes.starts_with(b"%PDF-"));
        assert!(bytes.ends_with(b"%%EOF\n"));
    }

    #[test]
    fn media_asset_rejects_other_types_and_a_stale_etag() {
        let req = r#"{"jsonrpc":"2.0","id":"1","method":"media.asset","params":{"system":"SNES","path":"/games/a.sfc","assetType":"video"}}"#;
        assert_eq!(parse(&dispatch(req))["error"]["code"], -32000);
        let req = r#"{"jsonrpc":"2.0","id":"1","method":"media.asset","params":{"system":"SNES","path":"/games/a.sfc","assetType":"manual","offset":10,"etag":"old"}}"#;
        assert_eq!(parse(&dispatch(req))["error"]["code"], -32000);
    }

    #[test]
    fn media_image_returns_base64_png() {
        use base64::Engine as _;
        let req = r#"{"jsonrpc":"2.0","id":"1","method":"media.image","params":{"system":"Arcade","path":"/games/pacman.zip","maxSize":128}}"#;
        let resp = parse(&dispatch(req));
        let data = resp["result"]["data"].as_str().expect("data string");
        assert!(!data.is_empty());
        assert_eq!(resp["result"]["contentType"], "image/png");
        // PNG magic survives the base64 round trip.
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(data)
            .expect("valid base64");
        assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
    }

    // Real Core rejects a bare path; the mock mirrors that so frontend
    // parameter regressions surface in dev, not on hardware.
    #[test]
    fn media_image_rejects_bare_path_but_accepts_media_id() {
        let req = r#"{"jsonrpc":"2.0","id":"1","method":"media.image","params":{"path":"/games/pacman.zip"}}"#;
        let resp = parse(&dispatch(req));
        assert_eq!(resp["error"]["code"], super::DOMAIN_ERROR_CODE);
        let req = r#"{"jsonrpc":"2.0","id":"2","method":"media.image","params":{"mediaId":42,"maxSize":64}}"#;
        let resp = parse(&dispatch(req));
        assert_eq!(resp["result"]["contentType"], "image/png");
    }

    #[test]
    fn tags_update_rejects_mixed_media_ref() {
        let req = r#"{"jsonrpc":"2.0","id":"1","method":"media.tags.update","params":{"mediaId":7,"system":"nes","path":"/g/x","add":["user:favorite"]}}"#;
        let resp = dispatch(req);
        assert!(resp.contains("cannot be mixed"), "{resp}");
    }

    #[test]
    fn tags_update_accepts_exclusive_refs() {
        let by_id = r#"{"jsonrpc":"2.0","id":"1","method":"media.tags.update","params":{"mediaId":7,"add":["user:favorite"]}}"#;
        assert!(dispatch(by_id).contains("\"tags\""));
        let by_pair = r#"{"jsonrpc":"2.0","id":"1","method":"media.tags.update","params":{"system":"nes","path":"/g/x","remove":["user:favorite"]}}"#;
        assert!(dispatch(by_pair).contains("\"tags\""));
    }

    // The tests below drive the stateful stores (user flags, decks, UI
    // events). Each test thread gets its own freshly seeded stores, so
    // they stay independent under a plain `cargo test` too.

    use crate::{decks, ui_events};
    use serde_json::json;
    use tokio::sync::mpsc::UnboundedReceiver;

    const ZELDA: &str = "/mock/games/NES/zelda.nes";
    const SMB: &str = "/mock/games/NES/smb.nes";

    /// One request through `dispatch`, answered as parsed JSON.
    fn call(method: &str, params: &Value, notifier: &Notifier) -> Value {
        let req = json!({ "jsonrpc": "2.0", "id": "1", "method": method, "params": params });
        parse(&dispatch_with_notifier(&req.to_string(), notifier))
    }

    fn error_message(resp: &Value) -> &str {
        assert_eq!(resp["error"]["code"], super::DOMAIN_ERROR_CODE, "{resp}");
        resp["error"]["message"].as_str().expect("message")
    }

    /// Every notification sent so far, in order.
    fn drain(rx: &mut UnboundedReceiver<Value>) -> Vec<Value> {
        std::iter::from_fn(|| rx.try_recv().ok()).collect()
    }

    fn search(params: &Value) -> Vec<Value> {
        let resp = call("media.search", params, &Notifier::noop());
        resp["result"]["results"]
            .as_array()
            .expect("results")
            .clone()
    }

    fn search_row(path: &str) -> Value {
        search(&json!({ "maxResults": 1000 }))
            .into_iter()
            .find(|row| row["path"] == path)
            .expect("row")
    }

    fn user_tags(row: &Value) -> Vec<String> {
        row["tags"]
            .as_array()
            .expect("tags")
            .iter()
            .filter(|tag| tag["type"] == "user")
            .filter_map(|tag| tag["tag"].as_str().map(str::to_string))
            .collect()
    }

    fn tags_update(path: &str, add: &[&str], remove: &[&str], notifier: &Notifier) -> Value {
        call(
            "media.tags.update",
            &json!({ "system": "NES", "path": path, "add": add, "remove": remove }),
            notifier,
        )
    }

    fn result_tags(resp: &Value) -> Vec<&str> {
        resp["result"]["tags"]
            .as_array()
            .expect("tags")
            .iter()
            .inspect(|tag| assert_eq!(tag["type"], "user"))
            .filter_map(|tag| tag["tag"].as_str())
            .collect()
    }

    #[test]
    fn every_user_list_is_seeded_and_disliked_stays_apart() {
        for flag in ["favorite", "liked", "disliked", "playlater"] {
            let rows = search(&json!({ "maxResults": 1000, "tags": [format!("user:{flag}")] }));
            assert!(!rows.is_empty(), "{flag} is seeded");
            assert!(rows
                .iter()
                .all(|row| user_tags(row).contains(&flag.to_string())));
        }
        for row in search(&json!({ "maxResults": 1000, "tags": ["user:disliked"] })) {
            let tags = user_tags(&row);
            assert!(!tags.contains(&"liked".to_string()), "{row}");
            assert!(!tags.contains(&"favorite".to_string()), "{row}");
        }
    }

    #[test]
    fn tags_update_sets_a_flag_and_announces_the_full_user_tags() {
        let (notifier, mut rx) = Notifier::channel();
        let flags = |row: &Value| -> Vec<String> {
            user_tags(row)
                .into_iter()
                .filter(|tag| !tag.starts_with("deck:"))
                .collect()
        };
        assert!(flags(&search_row(ZELDA)).is_empty());
        let resp = tags_update(ZELDA, &["user:liked", "user:playlater"], &[], &notifier);
        assert_eq!(result_tags(&resp), ["liked", "playlater"]);
        let sent = drain(&mut rx);
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0]["method"], "media.tags.changed");
        assert_eq!(
            sent[0]["params"],
            json!({
                "system": "NES",
                "path": ZELDA,
                "tags": [{ "type": "user", "tag": "liked" }, { "type": "user", "tag": "playlater" }],
            })
        );
        assert_eq!(flags(&search_row(ZELDA)), ["liked", "playlater"]);

        // Removing what is not set changes nothing and says nothing.
        let resp = tags_update(ZELDA, &[], &["user:favorite"], &notifier);
        assert_eq!(result_tags(&resp), ["liked", "playlater"]);
        assert!(drain(&mut rx).is_empty());

        let resp = tags_update(ZELDA, &[], &["user:liked"], &notifier);
        assert_eq!(result_tags(&resp), ["playlater"]);
        assert_eq!(
            drain(&mut rx)[0]["params"]["tags"].as_array().map(Vec::len),
            Some(1)
        );
    }

    #[test]
    fn disliked_and_liked_or_favorite_exclude_each_other() {
        let notifier = Notifier::noop();
        assert!(user_tags(&search_row(SMB)).contains(&"favorite".to_string()));
        tags_update(SMB, &["user:liked"], &[], &notifier);
        let resp = tags_update(SMB, &["user:disliked"], &[], &notifier);
        assert_eq!(result_tags(&resp), ["disliked"]);
        let resp = tags_update(SMB, &["user:favorite"], &[], &notifier);
        assert_eq!(result_tags(&resp), ["favorite"]);
        tags_update(SMB, &["user:disliked"], &[], &notifier);
        let resp = tags_update(SMB, &["user:liked"], &[], &notifier);
        assert_eq!(result_tags(&resp), ["liked"]);
    }

    #[test]
    fn tags_update_refuses_both_sides_and_tags_it_cannot_set() {
        let (notifier, mut rx) = Notifier::channel();
        let both = tags_update(ZELDA, &["user:liked", "user:disliked"], &[], &notifier);
        assert_eq!(
            error_message(&both),
            "invalid params: a game cannot be liked and disliked at once"
        );
        let both = tags_update(ZELDA, &["user:disliked", "user:favorite"], &[], &notifier);
        assert_eq!(
            error_message(&both),
            "invalid params: a favorite cannot be disliked"
        );
        // A remove beside the add is no conflict: adds win.
        let switch = tags_update(ZELDA, &["user:disliked"], &["user:liked"], &notifier);
        assert_eq!(result_tags(&switch), ["disliked"]);
        drain(&mut rx);

        let deck = tags_update(ZELDA, &["user:deck:0k3v9x2rq7bm"], &[], &notifier);
        assert!(error_message(&deck).contains("deck membership is managed"));
        let genre = tags_update(ZELDA, &["genre:rpg"], &[], &notifier);
        assert!(error_message(&genre).starts_with("invalid add tags:"));
        let none = tags_update(ZELDA, &[], &[], &notifier);
        assert_eq!(
            error_message(&none),
            "invalid params: add or remove is required"
        );
        assert!(drain(&mut rx).is_empty());
    }

    fn added_desc(flag: &str, max: usize, cursor: Option<&str>) -> Value {
        // Hidden rows are included because the hidden set is process
        // state other tests change while this one walks its pages.
        let mut params = json!({
            "maxResults": max,
            "tags": [format!("user:{flag}")],
            "sort": "added-desc",
            "includeHidden": true,
        });
        if let Some(cursor) = cursor {
            params["cursor"] = json!(cursor);
        }
        call("media.search", &params, &Notifier::noop())
    }

    fn paths(rows: &Value) -> Vec<String> {
        rows["result"]["results"]
            .as_array()
            .expect("results")
            .iter()
            .filter_map(|row| row["path"].as_str().map(str::to_string))
            .collect()
    }

    #[test]
    fn added_desc_puts_the_newest_first_then_undated_by_name() {
        use crate::library::{self, Flag};
        let all = added_desc("favorite", 1000, None);
        let rows = all["result"]["results"].as_array().expect("results");
        let times: Vec<Option<u64>> = rows
            .iter()
            .map(|row| library::set_time(row["path"].as_str().expect("path"), Flag::Favorite))
            .collect();
        let dated = times.iter().take_while(|at| at.is_some()).count();
        assert!(dated > 0 && dated < times.len(), "seed has both kinds");
        assert!(times[dated..].iter().all(Option::is_none));
        assert!(times[..dated].windows(2).all(|pair| pair[0] > pair[1]));
        let undated: Vec<String> = rows[dated..]
            .iter()
            .filter_map(|row| row["name"].as_str().map(str::to_lowercase))
            .collect();
        let mut sorted = undated.clone();
        sorted.sort();
        assert_eq!(undated, sorted);

        // Pages walk the same order without repeats or gaps.
        let mut walked = Vec::new();
        let mut cursor: Option<String> = None;
        loop {
            let page = added_desc("favorite", 4, cursor.as_deref());
            walked.extend(paths(&page));
            match page["result"]["pagination"]["nextCursor"].as_str() {
                Some(next) => cursor = Some(next.to_string()),
                None => break,
            }
        }
        assert_eq!(walked, paths(&all));

        // A flag set now is the newest.
        tags_update(ZELDA, &["user:favorite"], &[], &Notifier::noop());
        assert_eq!(paths(&added_desc("favorite", 1, None)), [ZELDA]);
    }

    #[test]
    fn added_desc_needs_a_user_list_filter() {
        let resp = call(
            "media.search",
            &json!({ "maxResults": 10, "sort": "added-desc", "tags": ["genre:rpg"] }),
            &Notifier::noop(),
        );
        assert!(error_message(&resp).starts_with("invalid params: sort added-desc"));
        let liked = added_desc("liked", 1000, None);
        assert!(!paths(&liked).is_empty());
    }

    fn deck(id: &str) -> Value {
        call("decks.get", &json!({ "deckId": id }), &Notifier::noop())["result"].clone()
    }

    fn deck_list(params: &Value) -> Vec<Value> {
        call("decks", params, &Notifier::noop())["result"]["decks"]
            .as_array()
            .expect("decks")
            .clone()
    }

    #[test]
    fn decks_lists_the_seeded_decks_without_items() {
        let decks = deck_list(&json!({}));
        let names: Vec<&str> = decks.iter().filter_map(|d| d["name"].as_str()).collect();
        assert_eq!(
            names,
            [
                "Couch co-op",
                "Weekend",
                "Club night",
                "Arcade classics",
                "Tapped deck"
            ]
        );
        assert!(decks.iter().all(|d| d.get("items").is_none()));
        assert!(decks.iter().all(|d| d.get("containsItemIds").is_none()));
        let by = |id: &str| decks.iter().find(|d| d["deckId"] == id).expect("deck");
        let couch = by(decks::COUCH_DECK_ID);
        assert_eq!(couch["itemCount"], 11);
        assert_eq!(
            (couch["owned"].clone(), couch["locked"].clone()),
            (json!(true), json!(false))
        );
        assert_eq!(by(decks::WEEKEND_DECK_ID)["itemCount"], 0);
        assert_eq!(by(decks::CLUB_DECK_ID)["locked"], true);
        let arcade = by(decks::ARCADE_DECK_ID);
        assert_eq!(arcade["owned"], false);
        assert_eq!(arcade["saved"], true);
        assert_eq!(arcade["ownedBy"], "wizzo");
        assert_eq!(arcade["hasImage"], true);
        let tapped = by(decks::TAPPED_DECK_ID);
        assert_eq!(
            (tapped["owned"].clone(), tapped["saved"].clone()),
            (json!(false), json!(false))
        );
    }

    #[test]
    fn decks_get_returns_games_cards_and_scripts() {
        let couch = deck(decks::COUCH_DECK_ID);
        let items = couch["items"].as_array().expect("items");
        assert_eq!(items.len(), 11);
        for (index, item) in items.iter().enumerate() {
            assert_eq!(item["position"], index + 1);
            assert!(item["id"].is_i64());
        }
        let games: Vec<&Value> = items.iter().filter(|i| i["media"].is_object()).collect();
        assert_eq!(games.len(), 9);
        assert!(games.iter().all(|g| g["kind"] == "script"));
        // Every game item says its file's flags, as Core does.
        assert!(games.iter().all(|g| g["media"]["userTags"].is_array()));
        assert_eq!(
            games
                .iter()
                .filter(|g| g["media"]["available"] == false)
                .count(),
            1
        );
        let card = items.iter().find(|i| i["kind"] == "card").expect("card");
        assert_eq!(card["hasImage"], true);
        assert!(card["cardId"].is_string());
        let script = items
            .iter()
            .find(|i| i["kind"] == "script" && i["media"].is_null())
            .expect("script");
        assert!(script["zapscript"].is_string());
        assert_eq!(deck(decks::WEEKEND_DECK_ID)["items"], json!([]));

        let missing = call("decks.get", &json!({ "deckId": "nope" }), &Notifier::noop());
        assert_eq!(error_message(&missing), "deck not found");
    }

    #[test]
    fn decks_with_a_game_name_the_items_linked_to_it() {
        let decks = deck_list(&json!({ "system": "NES", "path": ZELDA }));
        let zelda_id = deck(decks::COUCH_DECK_ID)["items"]
            .as_array()
            .expect("items")
            .iter()
            .find(|i| i["media"]["path"] == ZELDA)
            .expect("zelda item")["id"]
            .clone();
        for deck in &decks {
            let expected = if deck["deckId"] == decks::COUCH_DECK_ID {
                json!([zelda_id])
            } else {
                json!([])
            };
            assert_eq!(deck["containsItemIds"], expected, "{}", deck["name"]);
        }
        let half = call("decks", &json!({ "system": "NES" }), &Notifier::noop());
        assert!(error_message(&half).starts_with("invalid params"));
    }

    #[test]
    fn deck_membership_tags_follow_deck_contents() {
        let couch = format!("deck:{}", decks::COUCH_DECK_ID);
        assert!(user_tags(&search_row(ZELDA)).contains(&couch));
        let tapped = format!("deck:{}", decks::TAPPED_DECK_ID);
        assert!(user_tags(&search_row(SMB)).contains(&tapped));
        // Every seeded member is tagged, and nothing else is.
        let tagged = search(&json!({ "maxResults": 1000, "tags": [format!("user:{couch}")] }));
        assert_eq!(tagged.len(), 8);

        let zelda_id = deck(decks::COUCH_DECK_ID)["items"]
            .as_array()
            .expect("items")
            .iter()
            .find(|i| i["media"]["path"] == ZELDA)
            .expect("zelda item")["id"]
            .clone();
        let resp = call(
            "decks.update",
            &json!({ "deckId": decks::COUCH_DECK_ID, "removeItemIds": [zelda_id] }),
            &Notifier::noop(),
        );
        assert_eq!(resp["result"]["itemCount"], 10);
        assert!(!user_tags(&search_row(ZELDA)).contains(&couch));
    }

    #[test]
    fn decks_new_creates_an_owned_deck_and_announces_it() {
        let (notifier, mut rx) = Notifier::channel();
        let resp = call(
            "decks.new",
            &json!({
                "name": "  Racing  ",
                "items": [
                    { "kind": "media", "system": "NES", "path": ZELDA },
                    { "kind": "script", "name": "Random NES", "zapscript": "**launch.random:NES" },
                ],
            }),
            &notifier,
        );
        let created = &resp["result"];
        assert_eq!(created["name"], "Racing");
        assert_eq!(created["owned"], true);
        assert_eq!(created["itemCount"], 2);
        assert_eq!(created["items"][0]["media"]["name"], "The Legend of Zelda");
        assert_eq!(created["items"][0]["media"]["available"], true);
        let id = created["deckId"].as_str().expect("id");
        assert_eq!(
            drain(&mut rx),
            [
                json!({ "jsonrpc": "2.0", "method": "decks.changed", "params": { "deckId": id, "action": "created" } })
            ]
        );
        assert!(user_tags(&search_row(ZELDA)).contains(&format!("deck:{id}")));
        assert_eq!(deck_list(&json!({}))[0]["deckId"], id);

        let unnamed = call("decks.new", &json!({ "name": " ", "items": [] }), &notifier);
        assert_eq!(error_message(&unnamed), "invalid params: name is required");
        let unknown = call(
            "decks.new",
            &json!({ "name": "x", "items": [{ "kind": "media", "system": "NES", "path": "/nope" }] }),
            &notifier,
        );
        assert_eq!(error_message(&unknown), "invalid item 1: media not found");
        assert!(drain(&mut rx).is_empty());
    }

    #[test]
    fn decks_update_reorders_appends_removes_and_renames() {
        let (notifier, mut rx) = Notifier::channel();
        let update = |params: Value| {
            let mut params = params;
            params["deckId"] = json!(decks::WEEKEND_DECK_ID);
            call("decks.update", &params, &notifier)
        };
        let added = update(json!({ "addItems": [
            { "kind": "media", "system": "NES", "path": ZELDA },
            { "kind": "media", "system": "NES", "path": SMB },
            { "kind": "script", "name": "Random SNES", "zapscript": "**launch.random:SNES" },
        ] }));
        let ids: Vec<i64> = added["result"]["items"]
            .as_array()
            .expect("items")
            .iter()
            .filter_map(|i| i["id"].as_i64())
            .collect();
        assert_eq!(ids.len(), 3);
        assert_eq!(drain(&mut rx)[0]["params"]["action"], "updated");

        let reordered =
            update(json!({ "items": [{ "id": ids[2] }, { "id": ids[0] }, { "id": ids[1] }] }));
        let items = reordered["result"]["items"].as_array().expect("items");
        assert_eq!(items[0]["id"], ids[2]);
        assert_eq!(items[0]["position"], 1);
        assert_eq!(items[2]["id"], ids[1]);

        let renamed = update(json!({ "name": "Sunday", "removeItemIds": [ids[0]] }));
        assert_eq!(renamed["result"]["name"], "Sunday");
        assert_eq!(renamed["result"]["itemCount"], 2);

        let unknown = update(json!({ "items": [{ "id": 99_999 }] }));
        assert_eq!(error_message(&unknown), "deck item not found: item 99999");
        let repeated = update(json!({ "items": [{ "id": ids[1] }, { "id": ids[1] }] }));
        assert!(error_message(&repeated).starts_with("deck item listed more than once"));
        let empty_name = update(json!({ "name": "" }));
        assert_eq!(
            error_message(&empty_name),
            "invalid params: name cannot be empty"
        );
        let missing = call(
            "decks.update",
            &json!({ "deckId": "nope", "name": "x" }),
            &notifier,
        );
        assert_eq!(error_message(&missing), "deck not found");
    }

    #[test]
    fn locked_and_unowned_decks_are_read_only() {
        let notifier = Notifier::noop();
        for id in [
            decks::CLUB_DECK_ID,
            decks::ARCADE_DECK_ID,
            decks::TAPPED_DECK_ID,
        ] {
            let resp = call(
                "decks.update",
                &json!({ "deckId": id, "name": "Mine" }),
                &notifier,
            );
            assert_eq!(error_message(&resp), "deck is read-only", "{id}");
            let cover = call(
                "decks.update",
                &json!({ "deckId": id, "cover": { "kind": "none" } }),
                &notifier,
            );
            assert_eq!(error_message(&cover), "deck is read-only", "{id}");
            // Asking for no change answers with the deck as it is.
            let unchanged = call("decks.update", &json!({ "deckId": id }), &notifier);
            assert_eq!(unchanged["result"]["deckId"], id);
        }
    }

    #[test]
    fn decks_stop_at_the_item_limit() {
        let items: Vec<Value> = (0..115)
            .map(|n| json!({ "kind": "script", "name": format!("S{n}"), "zapscript": "**echo:x" }))
            .collect();
        let resp = call(
            "decks.update",
            &json!({ "deckId": decks::COUCH_DECK_ID, "addItems": items }),
            &Notifier::noop(),
        );
        assert_eq!(error_message(&resp), "deck item limit reached");
        assert_eq!(deck(decks::COUCH_DECK_ID)["itemCount"], 11);
    }

    fn deck_image(params: &Value) -> Value {
        call("decks.image", params, &Notifier::noop())
    }

    #[test]
    fn deck_covers_set_from_a_game_render_through_decks_image() {
        let notifier = Notifier::noop();
        let weekend = json!({ "deckId": decks::WEEKEND_DECK_ID, "maxSize": 64 });
        assert_eq!(error_message(&deck_image(&weekend)), "image not found");

        let set = call(
            "decks.update",
            &json!({ "deckId": decks::WEEKEND_DECK_ID, "cover": { "kind": "media", "system": "NES", "path": ZELDA } }),
            &notifier,
        );
        assert_eq!(set["result"]["hasImage"], true);
        let cover = deck_image(&weekend);
        assert_eq!(cover["result"]["typeTag"], "deck:cover");
        assert_eq!(cover["result"]["delivery"], "inline");
        assert_eq!(cover["result"]["contentType"], "image/png");
        let game = call(
            "media.image",
            &json!({ "system": "NES", "path": ZELDA, "maxSize": 64 }),
            &notifier,
        );
        assert_eq!(cover["result"]["data"], game["result"]["data"]);

        let file = call(
            "decks.update",
            &json!({ "deckId": decks::WEEKEND_DECK_ID, "cover": { "kind": "file", "path": "relative.png" } }),
            &notifier,
        );
        assert!(error_message(&file).starts_with("invalid params"));
        let cleared = call(
            "decks.update",
            &json!({ "deckId": decks::WEEKEND_DECK_ID, "cover": { "kind": "none" } }),
            &notifier,
        );
        assert_eq!(cleared["result"]["hasImage"], false);
        assert_eq!(error_message(&deck_image(&weekend)), "image not found");

        let saved = deck_image(&json!({ "deckId": decks::ARCADE_DECK_ID }));
        assert_eq!(saved["result"]["typeTag"], "deck:cover");
    }

    #[test]
    fn decks_image_draws_card_art_but_not_game_items() {
        let items = deck(decks::COUCH_DECK_ID)["items"].clone();
        let items = items.as_array().expect("items");
        let card = items.iter().find(|i| i["kind"] == "card").expect("card");
        let art = deck_image(&json!({ "deckId": decks::COUCH_DECK_ID, "itemId": card["id"] }));
        assert_eq!(art["result"]["typeTag"], "deck:card");
        assert!(art["result"]["data"]
            .as_str()
            .is_some_and(|d| !d.is_empty()));
        let game = items.iter().find(|i| i["media"].is_object()).expect("game");
        let none = deck_image(&json!({ "deckId": decks::COUCH_DECK_ID, "itemId": game["id"] }));
        assert_eq!(error_message(&none), "image not found");
        let missing = deck_image(&json!({ "deckId": decks::COUCH_DECK_ID, "itemId": 99_999 }));
        assert_eq!(error_message(&missing), "deck item not found");
    }

    #[test]
    fn decks_delete_removes_a_deck_and_its_membership_tags() {
        let (notifier, mut rx) = Notifier::channel();
        let tapped = format!("deck:{}", decks::TAPPED_DECK_ID);
        assert!(user_tags(&search_row(SMB)).contains(&tapped));
        let resp = call(
            "decks.delete",
            &json!({ "deckId": decks::TAPPED_DECK_ID }),
            &notifier,
        );
        assert!(resp["result"].is_null() && resp["error"].is_null());
        assert_eq!(
            drain(&mut rx)[0]["params"],
            json!({ "deckId": decks::TAPPED_DECK_ID, "action": "deleted" })
        );
        assert!(!user_tags(&search_row(SMB)).contains(&tapped));
        assert_eq!(deck_list(&json!({})).len(), 4);
        let again = call(
            "decks.delete",
            &json!({ "deckId": decks::TAPPED_DECK_ID }),
            &notifier,
        );
        assert_eq!(error_message(&again), "deck not found");
    }

    fn ui_changed(rx: &mut UnboundedReceiver<Value>) -> Value {
        let sent = drain(rx);
        let changed: Vec<&Value> = sent
            .iter()
            .filter(|n| n["method"] == "ui.changed")
            .collect();
        assert_eq!(changed.len(), 1, "{sent:?}");
        changed[0]["params"].clone()
    }

    fn run(text: &str, notifier: &Notifier) -> Value {
        call("run", &json!({ "text": text }), notifier)
    }

    #[test]
    fn ui_starts_with_nothing_open() {
        let state = call("ui", &json!({}), &Notifier::noop());
        assert_eq!(
            state["result"],
            json!({ "revision": 0, "events": [], "resolved": [] })
        );
    }

    #[tokio::test]
    async fn a_deck_playlist_opens_a_picker_of_its_items() {
        let (notifier, mut rx) = Notifier::channel();
        let resp = run(
            &format!("**playlist.open:deck://{}", decks::COUCH_DECK_ID),
            &notifier,
        );
        assert!(resp["error"].is_null(), "{resp}");
        let changed = ui_changed(&mut rx);
        assert_eq!(changed["revision"], 1);
        assert_eq!(changed["resolved"], json!([]));
        let event = &changed["events"][0];
        assert_eq!(event["kind"], "picker");
        assert_eq!(event["title"], "Couch co-op");
        assert_eq!(event["dismissible"], true);
        assert!(event["expiresAt"].is_string() && event["createdAt"].is_string());

        let items = deck(decks::COUCH_DECK_ID)["items"].clone();
        let items = items.as_array().expect("items");
        let choices = event["choices"].as_array().expect("choices");
        assert_eq!(choices.len(), items.len());
        for (choice, item) in choices.iter().zip(items) {
            assert_eq!(choice["id"], item["id"].to_string());
            assert_eq!(choice["label"], item["name"]);
            if item["media"]["available"] == true {
                assert_eq!(choice["media"]["system"], item["media"]["system"]);
                assert_eq!(choice["media"]["path"], item["media"]["path"]);
                assert_eq!(choice["media"]["name"], item["media"]["name"]);
            } else {
                assert!(choice.get("media").is_none());
            }
        }
        assert_eq!(event["selectedChoiceId"], choices[0]["id"]);
        assert_eq!(
            call("ui", &json!({}), &notifier)["result"]["events"][0],
            *event
        );

        let missing = run("**playlist.open:deck://nope", &notifier);
        assert_eq!(error_message(&missing), "deck not found");
        let empty = run(
            &format!("**playlist.open:deck://{}", decks::WEEKEND_DECK_ID),
            &notifier,
        );
        assert_eq!(error_message(&empty), "playlist is empty");
    }

    #[tokio::test]
    async fn selecting_a_picker_choice_resolves_it_and_launches_the_game() {
        let (notifier, mut rx) = Notifier::channel();
        run(
            &format!("**playlist.open:deck://{}", decks::COUCH_DECK_ID),
            &notifier,
        );
        let opened = ui_changed(&mut rx);
        let event_id = opened["events"][0]["id"].as_str().expect("id").to_string();
        let zelda = opened["events"][0]["choices"]
            .as_array()
            .expect("choices")
            .iter()
            .find(|c| c["media"]["path"] == ZELDA)
            .expect("zelda choice")["id"]
            .clone();

        let resp = call(
            "ui.respond",
            &json!({ "id": event_id, "action": "select", "choiceId": zelda }),
            &notifier,
        );
        assert!(
            resp["result"].is_null() && resp["error"].is_null(),
            "{resp}"
        );
        let sent = drain(&mut rx);
        assert_eq!(sent[0]["method"], "ui.changed");
        assert_eq!(
            sent[0]["params"],
            json!({
                "revision": 2,
                "events": [],
                "resolved": [{ "id": event_id, "outcome": "selected", "choiceId": zelda }],
            })
        );
        assert_eq!(sent[1]["method"], "media.started");
        assert_eq!(sent[1]["params"]["zapScript"], "@NES/zelda.nes");

        let stale = call(
            "ui.respond",
            &json!({ "id": event_id, "action": "dismiss" }),
            &notifier,
        );
        assert_eq!(
            error_message(&stale),
            "UI response failed: no active UI event"
        );
    }

    #[tokio::test]
    async fn ui_respond_validates_like_core() {
        let (notifier, mut rx) = Notifier::channel();
        run(
            &format!("**playlist.open:deck://{}", decks::COUCH_DECK_ID),
            &notifier,
        );
        let id = ui_changed(&mut rx)["events"][0]["id"]
            .as_str()
            .expect("id")
            .to_string();
        let respond = |params: Value| call("ui.respond", &params, &notifier);

        let cases = [
            (
                json!({ "id": "stale", "action": "dismiss" }),
                "UI response failed: UI event is not active",
            ),
            (
                json!({ "id": id, "action": "confirm" }),
                "UI response failed: invalid UI response action",
            ),
            (
                json!({ "id": id, "action": "select" }),
                "UI response failed: choice ID is required",
            ),
            (
                json!({ "id": id, "action": "select", "choiceId": "nope" }),
                "UI response failed: UI choice was not found",
            ),
            (
                json!({ "id": id, "action": "launch" }),
                "invalid params: action must be one of dismiss, select, confirm",
            ),
            (
                json!({ "action": "dismiss" }),
                "invalid params: id is required",
            ),
        ];
        for (params, message) in cases {
            assert_eq!(error_message(&respond(params.clone())), message, "{params}");
        }
        assert!(
            drain(&mut rx).is_empty(),
            "a refused answer changes nothing"
        );

        let dismissed = respond(json!({ "id": id, "action": "dismiss" }));
        assert!(dismissed["error"].is_null());
        assert_eq!(
            ui_changed(&mut rx)["resolved"],
            json!([{ "id": id, "outcome": "dismissed" }])
        );
    }

    #[tokio::test]
    async fn a_new_event_supersedes_the_one_showing() {
        let (notifier, mut rx) = Notifier::channel();
        run("**mock.notice:Card saved", &notifier);
        let notice = ui_changed(&mut rx);
        let notice_event = &notice["events"][0];
        assert_eq!(notice_event["kind"], "notice");
        assert_eq!(notice_event["message"], "Card saved");
        let notice_id = notice_event["id"].clone();

        run("**mock.confirm", &notifier);
        let confirm = ui_changed(&mut rx);
        assert_eq!(confirm["revision"], 2);
        assert_eq!(confirm["events"][0]["kind"], "confirm");
        assert_eq!(
            confirm["resolved"],
            json!([{ "id": notice_id, "outcome": "superseded" }])
        );
        let confirm_id = confirm["events"][0]["id"].clone();
        let select = call(
            "ui.respond",
            &json!({ "id": confirm_id, "action": "select", "choiceId": "1" }),
            &notifier,
        );
        assert_eq!(
            error_message(&select),
            "UI response failed: invalid UI response action"
        );
        call(
            "ui.respond",
            &json!({ "id": confirm_id, "action": "confirm" }),
            &notifier,
        );
        assert_eq!(
            ui_changed(&mut rx)["resolved"],
            json!([{ "id": confirm_id, "outcome": "confirmed" }])
        );
    }

    #[tokio::test]
    async fn the_mock_loader_completes_and_cannot_be_dismissed() {
        let (notifier, mut rx) = Notifier::channel();
        run("**mock.loader", &notifier);
        let opened = ui_changed(&mut rx);
        let event = &opened["events"][0];
        assert_eq!(event["kind"], "loader");
        assert_eq!(event["dismissible"], false);
        assert!(event.get("expiresAt").is_none());
        let id = event["id"].as_str().expect("id").to_string();
        let dismiss = call(
            "ui.respond",
            &json!({ "id": id, "action": "dismiss" }),
            &notifier,
        );
        assert_eq!(
            error_message(&dismiss),
            "UI response failed: UI event is not dismissible"
        );

        // What the 3 s timer runs.
        assert!(ui_events::complete_loader(&id, &notifier));
        let done = ui_changed(&mut rx);
        assert_eq!(
            done["resolved"],
            json!([{ "id": id, "outcome": "completed" }])
        );
        assert_eq!(done["events"], json!([]));
        assert!(!ui_events::complete_loader(&id, &notifier), "only once");
    }

    #[tokio::test]
    async fn an_open_event_times_out() {
        let (notifier, mut rx) = Notifier::channel();
        run(
            &format!("**playlist.open:deck://{}", decks::ARCADE_DECK_ID),
            &notifier,
        );
        let id = ui_changed(&mut rx)["events"][0]["id"]
            .as_str()
            .expect("id")
            .to_string();
        // What the 30 s timer runs.
        assert!(ui_events::time_out(&id, &notifier));
        let changed = ui_changed(&mut rx);
        assert_eq!(changed["revision"], 2);
        assert_eq!(
            changed["resolved"],
            json!([{ "id": id, "outcome": "timed_out" }])
        );
        assert_eq!(
            call("ui", &json!({}), &notifier)["result"]["events"],
            json!([])
        );
    }

    #[tokio::test]
    async fn shown_restarts_the_expiry_once() {
        let (notifier, mut rx) = Notifier::channel();
        run(
            &format!("**playlist.open:deck://{}", decks::ARCADE_DECK_ID),
            &notifier,
        );
        let id = ui_changed(&mut rx)["events"][0]["id"]
            .as_str()
            .expect("id")
            .to_string();
        let shown = call("ui.shown", &json!({ "id": id }), &notifier);
        assert_eq!(shown["result"], Value::Null);
        let changed = ui_changed(&mut rx);
        assert_eq!(changed["revision"], 2);
        assert_eq!(changed["events"][0]["id"], json!(id));
        assert!(changed["events"][0]["expiresAt"].is_string());
        // A repeat, and an id that is not showing, change nothing.
        call("ui.shown", &json!({ "id": id }), &notifier);
        call("ui.shown", &json!({ "id": "gone" }), &notifier);
        assert_eq!(call("ui", &json!({}), &notifier)["result"]["revision"], 2);
        assert!(call("ui.shown", &json!({}), &notifier)["error"].is_object());
    }
}
