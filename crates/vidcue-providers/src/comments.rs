//! A video's comments from YouTube's WEB `next` endpoint. The watch response carries the token
//! for the first page; each page is one `next` POST with `{"continuation": token}` and ends with
//! the token for the page after it. Two comment formats are read: the current one, where a
//! `commentViewModel` names an entity in `frameworkUpdates`, and the older `commentRenderer`.
//! Labels (times, like and reply counts) stay as the server localized them.

use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};

/// Bounds for one page: YouTube sends about twenty threads; a body this long is not a comment.
const MAX_COMMENTS: usize = 100;
const MAX_TEXT_CHARS: usize = 10_000;
const MAX_TOKEN_LEN: usize = 4096;

/// The request body for one comments page.
pub fn request(token: &str) -> Value {
    json!({ "continuation": token })
}

/// Whether `token` can be sent back as a continuation (no empty or oversized values).
pub fn valid_token(token: &str) -> bool {
    !token.is_empty() && token.len() <= MAX_TOKEN_LEN && token.bytes().all(|b| b.is_ascii_graphic())
}

/// The first comments page token in a watch `next` response: the comment item section in the
/// results, else the comments engagement panel.
pub fn first_token(next: &Value) -> Option<String> {
    let mut sections = Vec::new();
    collect(next, "itemSectionRenderer", &mut sections);
    let from_section = sections
        .into_iter()
        .filter(|s| s["sectionIdentifier"] == "comment-item-section")
        .find_map(continuation_token);
    from_section.or_else(|| {
        let mut panels = Vec::new();
        collect(next, "engagementPanelSectionListRenderer", &mut panels);
        panels
            .into_iter()
            .filter(|p| p["panelIdentifier"] == "engagement-panel-comments-section")
            .find_map(|p| p.get("content").and_then(continuation_token))
    })
}

/// The message YouTube shows instead of comments ("Comments are turned off."), if any.
pub fn notice(next: &Value) -> Option<String> {
    let mut sections = Vec::new();
    collect(next, "itemSectionRenderer", &mut sections);
    sections
        .into_iter()
        .filter(|s| s["sectionIdentifier"] == "comment-item-section")
        .find_map(message)
}

/// One comments page:
/// `{"comments":[…], "continuation", "count_text", "sort":[{label, token, selected}], "notice"}`.
/// Absent values are left out.
pub fn parse(page: &Value) -> Value {
    let mut entities: HashMap<&str, &Value> = HashMap::new();
    if let Some(mutations) = page
        .pointer("/frameworkUpdates/entityBatchUpdate/mutations")
        .and_then(Value::as_array)
    {
        for m in mutations {
            if let (Some(key), Some(payload)) = (
                m["entityKey"].as_str(),
                m.pointer("/payload/commentEntityPayload"),
            ) {
                entities.insert(key, payload);
            }
        }
    }
    let mut items: Vec<&Value> = Vec::new();
    for endpoint in page["onResponseReceivedEndpoints"]
        .as_array()
        .into_iter()
        .flatten()
    {
        for command in [
            "reloadContinuationItemsCommand",
            "appendContinuationItemsAction",
        ] {
            if let Some(list) = endpoint
                .get(command)
                .and_then(|c| c["continuationItems"].as_array())
            {
                items.extend(list);
            }
        }
    }
    let mut out = Map::new();
    let mut comments = Vec::new();
    let mut seen = HashSet::new();
    let mut continuation = None;
    for item in items {
        if let Some(header) = item.get("commentsHeaderRenderer") {
            let count = header
                .get("countText")
                .map(crate::browse::text)
                .filter(|t| !t.is_empty())
                .or_else(|| header.get("commentsCount").map(crate::browse::text));
            if let Some(count) = count.filter(|t| !t.is_empty()) {
                out.insert("count_text".into(), count.into());
            }
            let sort: Vec<Value> = header
                .pointer("/sortMenu/sortFilterSubMenuRenderer/subMenuItems")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|option| {
                    let label = option.get("title").map(crate::browse::text)?;
                    let token = option
                        .pointer("/serviceEndpoint/continuationCommand/token")
                        .and_then(Value::as_str)
                        .filter(|t| valid_token(t))?;
                    (!label.is_empty()).then(|| {
                        json!({"label": label, "token": token,
                               "selected": option["selected"].as_bool().unwrap_or(false)})
                    })
                })
                .collect();
            if !sort.is_empty() {
                out.insert("sort".into(), sort.into());
            }
        } else if let Some(thread) = item.get("commentThreadRenderer") {
            let comment = if let Some(view) = thread.pointer("/commentViewModel/commentViewModel") {
                view_model(view, &entities)
            } else {
                thread
                    .pointer("/comment/commentRenderer")
                    .and_then(renderer)
            };
            let Some(mut comment) = comment else { continue };
            if let Some(token) = thread.get("replies").and_then(continuation_token) {
                comment["replies_token"] = token.into();
            }
            push(&mut comments, &mut seen, comment);
        } else if let Some(view) = item.get("commentViewModel") {
            if let Some(comment) = view_model(view, &entities) {
                push(&mut comments, &mut seen, comment);
            }
        } else if let Some(comment) = item.get("commentRenderer").and_then(renderer) {
            push(&mut comments, &mut seen, comment);
        } else if let Some(next) = item.get("continuationItemRenderer") {
            continuation = continuation.or_else(|| continuation_token(next));
        } else if let Some(text) = message(item) {
            out.entry("notice").or_insert(text.into());
        }
    }
    out.insert("comments".into(), comments.into());
    if let Some(token) = continuation {
        out.insert("continuation".into(), token.into());
    }
    Value::Object(out)
}

fn push(comments: &mut Vec<Value>, seen: &mut HashSet<String>, comment: Value) {
    let id = comment["id"].as_str().unwrap_or_default().to_owned();
    if comments.len() < MAX_COMMENTS && !id.is_empty() && seen.insert(id) {
        comments.push(comment);
    }
}

/// Current format: the view model holds only keys; the text lives in the entity mutation.
fn view_model(view: &Value, entities: &HashMap<&str, &Value>) -> Option<Value> {
    let payload = entities.get(view["commentKey"].as_str()?)?;
    let properties = &payload["properties"];
    let author = &payload["author"];
    let toolbar = &payload["toolbar"];
    let id = properties["commentId"]
        .as_str()
        .or_else(|| view["commentId"].as_str())?;
    let avatar = author["avatarThumbnailUrl"].as_str().or_else(|| {
        payload
            .pointer("/avatar/image/sources")
            .and_then(Value::as_array)
            .and_then(|s| s.last())
            .and_then(|s| s["url"].as_str())
    });
    Some(comment(Fields {
        id,
        author: label(&author["displayName"]),
        channel_id: author["channelId"].as_str().unwrap_or_default(),
        avatar,
        text: label(&properties["content"]["content"]),
        published: label(&properties["publishedTime"]),
        likes: label(&toolbar["likeCountNotliked"]),
        replies: label(&toolbar["replyCount"]),
        creator: author["isCreator"].as_bool().unwrap_or(false),
        verified: author["isVerified"].as_bool().unwrap_or(false),
    }))
}

/// Older format: everything is inline in the renderer.
fn renderer(r: &Value) -> Option<Value> {
    let id = r["commentId"].as_str()?;
    let avatar = r
        .pointer("/authorThumbnail/thumbnails")
        .and_then(Value::as_array)
        .and_then(|t| t.last())
        .and_then(|t| t["url"].as_str());
    let replies = match &r["replyCount"] {
        Value::Number(n) => n.to_string(),
        other => label(other),
    };
    Some(comment(Fields {
        id,
        author: label(&r["authorText"]),
        channel_id: r
            .pointer("/authorEndpoint/browseEndpoint/browseId")
            .and_then(Value::as_str)
            .unwrap_or_default(),
        avatar,
        text: label(&r["contentText"]),
        published: label(&r["publishedTimeText"]),
        likes: label(&r["voteCount"]),
        replies,
        creator: r["authorIsChannelOwner"].as_bool().unwrap_or(false),
        verified: r.get("authorCommentBadge").is_some(),
    }))
}

struct Fields<'a> {
    id: &'a str,
    author: String,
    channel_id: &'a str,
    avatar: Option<&'a str>,
    text: String,
    published: String,
    likes: String,
    replies: String,
    creator: bool,
    verified: bool,
}

fn comment(f: Fields) -> Value {
    let mut out = Map::new();
    out.insert("id".into(), f.id.into());
    out.insert("author".into(), f.author.into());
    if vidcue_core::is_channel_id(f.channel_id) {
        out.insert("author_channel_id".into(), f.channel_id.into());
    }
    if let Some(avatar) = f.avatar.and_then(https) {
        out.insert("avatar".into(), avatar.into());
    }
    let text: String = f.text.chars().take(MAX_TEXT_CHARS).collect();
    out.insert("text".into(), text.into());
    for (key, value) in [
        ("published_text", f.published),
        // "0" is how an unliked comment's toolbar reads; it is not worth a label.
        ("like_text", f.likes),
        ("reply_count_text", f.replies),
    ] {
        if !value.is_empty() && value != "0" {
            out.insert(key.into(), value.into());
        }
    }
    if f.creator {
        out.insert("creator".into(), true.into());
    }
    if f.verified {
        out.insert("verified".into(), true.into());
    }
    Value::Object(out)
}

/// Protocol-relative avatars become https; anything other than https is dropped.
fn https(url: &str) -> Option<String> {
    let url = if url.starts_with("//") {
        format!("https:{url}")
    } else {
        url.to_owned()
    };
    url.starts_with("https://").then_some(url)
}

fn label(value: &Value) -> String {
    crate::browse::text(value).trim().to_owned()
}

/// The first continuation token under `value`, in either the endpoint or the button form.
fn continuation_token(value: &Value) -> Option<String> {
    let mut commands = Vec::new();
    collect(value, "continuationCommand", &mut commands);
    commands
        .into_iter()
        .filter_map(|c| c["token"].as_str())
        .find(|t| valid_token(t))
        .map(str::to_owned)
}

fn message(value: &Value) -> Option<String> {
    let mut messages = Vec::new();
    collect(value, "messageRenderer", &mut messages);
    messages.into_iter().find_map(|m| {
        ["text", "subtext"]
            .iter()
            .filter_map(|key| m.get(*key))
            .map(label)
            .find(|t| !t.is_empty())
    })
}

/// Every value stored under `key`, depth first; values under a match are not searched again.
fn collect<'a>(value: &'a Value, key: &str, out: &mut Vec<&'a Value>) {
    match value {
        Value::Object(map) => {
            for (name, child) in map {
                if name == key {
                    out.push(child);
                } else {
                    collect(child, key, out);
                }
            }
        }
        Value::Array(items) => items.iter().for_each(|v| collect(v, key, out)),
        _ => {}
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A watch `next` response whose results hold the comment section and whose engagement
    /// panel holds a different token, so the section's precedence is visible.
    pub(crate) fn watch_response(section: Value) -> Value {
        json!({
            "contents": {"twoColumnWatchNextResults": {
                "results": {"results": {"contents": [
                    {"videoPrimaryInfoRenderer": {"dateText": {"simpleText": "Nov 2, 2026"}}},
                    {"itemSectionRenderer": {"sectionIdentifier": "comment-item-section",
                                             "contents": [section]}}
                ]}},
                "secondaryResults": {"secondaryResults": {"results": [
                    {"continuationItemRenderer": {"continuationEndpoint": {
                        "continuationCommand": {"token": "related-token"}}}}
                ]}}
            }},
            "engagementPanels": [{"engagementPanelSectionListRenderer": {
                "panelIdentifier": "engagement-panel-comments-section",
                "content": {"sectionListRenderer": {"contents": [{"itemSectionRenderer": {
                    "contents": [{"continuationItemRenderer": {"continuationEndpoint": {
                        "continuationCommand": {"token": "panel-token"}}}}]
                }}]}}
            }}]
        })
    }

    fn token_item(token: &str) -> Value {
        json!({"continuationItemRenderer": {"continuationEndpoint": {
            "continuationCommand": {"token": token}}}})
    }

    #[test]
    fn first_token_prefers_the_comment_section_and_never_the_related_feed() {
        let next = watch_response(token_item("section-token"));
        assert_eq!(first_token(&next).as_deref(), Some("section-token"));
        let mut panel_only = next.clone();
        panel_only["contents"]["twoColumnWatchNextResults"]["results"]["results"]["contents"]
            .as_array_mut()
            .unwrap()
            .pop();
        assert_eq!(first_token(&panel_only).as_deref(), Some("panel-token"));
        panel_only["engagementPanels"] = json!([]);
        assert_eq!(first_token(&panel_only), None, "related token is not used");
        assert_eq!(first_token(&json!({})), None);
    }

    #[test]
    fn disabled_comments_give_the_notice_and_no_token() {
        let next = watch_response(json!({"messageRenderer": {
            "text": {"runs": [{"text": "Comments are turned off. "}, {"text": "Learn more"}]}}}));
        let mut next = next;
        next["engagementPanels"] = json!([]);
        assert_eq!(first_token(&next), None);
        assert_eq!(
            notice(&next).as_deref(),
            Some("Comments are turned off. Learn more")
        );
        assert_eq!(notice(&watch_response(token_item("t"))), None);
    }

    #[test]
    fn view_model_page_joins_entities_header_sort_and_next_token() {
        let page = json!({
            "onResponseReceivedEndpoints": [
                {"reloadContinuationItemsCommand": {"targetId": "comments-section", "continuationItems": [
                    {"commentsHeaderRenderer": {
                        "countText": {"runs": [{"text": "1,234"}, {"text": " Comments"}]},
                        "sortMenu": {"sortFilterSubMenuRenderer": {"subMenuItems": [
                            {"title": "Top", "selected": true,
                             "serviceEndpoint": {"continuationCommand": {"token": "top-token"}}},
                            {"title": "Newest", "selected": false,
                             "serviceEndpoint": {"continuationCommand": {"token": "new-token"}}}
                        ]}}
                    }}
                ]}},
                {"reloadContinuationItemsCommand": {"targetId": "comments-section", "continuationItems": [
                    {"commentThreadRenderer": {
                        "commentViewModel": {"commentViewModel": {"commentKey": "key-a", "commentId": "Ugx-a"}},
                        "replies": {"commentRepliesRenderer": {"contents": [token_item("reply-a")]}}
                    }},
                    {"commentThreadRenderer": {
                        "commentViewModel": {"commentViewModel": {"commentKey": "key-b"}}
                    }},
                    {"commentThreadRenderer": {
                        "commentViewModel": {"commentViewModel": {"commentKey": "missing"}}
                    }},
                    {"continuationItemRenderer": {"continuationEndpoint": {
                        "continuationCommand": {"token": "page-2"}}}}
                ]}}
            ],
            "frameworkUpdates": {"entityBatchUpdate": {"mutations": [
                {"entityKey": "key-a", "payload": {"commentEntityPayload": {
                    "properties": {"commentId": "Ugx-a", "content": {"content": "Great at 1:23\nsecond line"},
                                   "publishedTime": "2 days ago"},
                    "author": {"displayName": "@viewer", "channelId": "UCaaaaaaaaaaaaaaaaaaaaaa",
                               "avatarThumbnailUrl": "//yt3.ggpht.com/a", "isVerified": true, "isCreator": false},
                    "toolbar": {"likeCountNotliked": "1.2K", "replyCount": "12"}
                }}},
                {"entityKey": "key-b", "payload": {"commentEntityPayload": {
                    "properties": {"commentId": "Ugx-b", "content": {"content": "Hello"},
                                   "publishedTime": "1 hour ago (edited)"},
                    "author": {"displayName": "@maker", "channelId": "not-a-channel",
                               "avatarThumbnailUrl": "http://insecure.invalid/b", "isCreator": true},
                    "toolbar": {"likeCountNotliked": "0", "replyCount": ""}
                }}},
                {"entityKey": "toolbar-a", "payload": {"engagementToolbarStateEntityPayload": {}}}
            ]}}
        });
        let parsed = parse(&page);
        assert_eq!(parsed["count_text"], "1,234 Comments");
        assert_eq!(parsed["continuation"], "page-2");
        assert_eq!(
            parsed["sort"],
            json!([{"label":"Top","token":"top-token","selected":true},
                   {"label":"Newest","token":"new-token","selected":false}])
        );
        let comments = parsed["comments"].as_array().unwrap();
        assert_eq!(comments.len(), 2, "an unknown entity key is skipped");
        assert_eq!(
            comments[0],
            json!({"id":"Ugx-a","author":"@viewer","author_channel_id":"UCaaaaaaaaaaaaaaaaaaaaaa",
                   "avatar":"https://yt3.ggpht.com/a","text":"Great at 1:23\nsecond line",
                   "published_text":"2 days ago","like_text":"1.2K","reply_count_text":"12",
                   "verified":true,"replies_token":"reply-a"})
        );
        assert_eq!(
            comments[1],
            json!({"id":"Ugx-b","author":"@maker","text":"Hello",
                   "published_text":"1 hour ago (edited)","creator":true})
        );
    }

    #[test]
    fn legacy_renderer_append_page_reads_inline_fields_and_dedupes() {
        let thread = json!({"commentThreadRenderer": {"comment": {"commentRenderer": {
            "commentId": "old-1",
            "authorText": {"simpleText": "Old author"},
            "authorThumbnail": {"thumbnails": [{"url": "https://yt3.ggpht.com/s"},
                                               {"url": "https://yt3.ggpht.com/l"}]},
            "authorEndpoint": {"browseEndpoint": {"browseId": "UCbbbbbbbbbbbbbbbbbbbbbb"}},
            "contentText": {"runs": [{"text": "First "}, {"text": "comment"}]},
            "publishedTimeText": {"runs": [{"text": "3 years ago"}]},
            "voteCount": {"simpleText": "42"},
            "replyCount": 3,
            "authorIsChannelOwner": true,
            "authorCommentBadge": {}
        }}}});
        let page = json!({"onResponseReceivedEndpoints": [{"appendContinuationItemsAction": {
            "continuationItems": [thread.clone(), thread,
                {"continuationItemRenderer": {"button": {"buttonRenderer": {"command": {
                    "continuationCommand": {"token": "page-3"}}}}}}]
        }}]});
        let parsed = parse(&page);
        assert_eq!(parsed["continuation"], "page-3");
        assert_eq!(
            parsed["comments"],
            json!([{"id":"old-1","author":"Old author","author_channel_id":"UCbbbbbbbbbbbbbbbbbbbbbb",
                    "avatar":"https://yt3.ggpht.com/l","text":"First comment",
                    "published_text":"3 years ago","like_text":"42","reply_count_text":"3",
                    "creator":true,"verified":true}])
        );
        assert!(parsed.get("count_text").is_none());
        assert!(parsed.get("sort").is_none());
    }

    #[test]
    fn last_page_and_empty_responses_have_no_continuation() {
        let parsed = parse(&json!({"onResponseReceivedEndpoints": [
            {"appendContinuationItemsAction": {"continuationItems": []}}]}));
        assert_eq!(parsed, json!({"comments": []}));
        assert_eq!(parse(&json!({})), json!({"comments": []}));
    }

    #[test]
    fn tokens_are_bounded() {
        assert!(valid_token("Eg0SC2FiY2RlZmdoaWpr"));
        assert!(!valid_token(""));
        assert!(!valid_token("has space"));
        assert!(!valid_token(&"a".repeat(MAX_TOKEN_LEN + 1)));
        assert_eq!(request("t"), json!({"continuation": "t"}));
    }
}
