use super::channels::{BrowsersUpdate, HeaderUpdate, NtfyUpdate, TelegramUpdate, WebhookUpdate};
use super::discord::{embed_size, MAX_EMBEDS};
use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// A local HTTP server that answers each connection with the next canned
/// response and keeps the bodies it got.
async fn mock_server(responses: Vec<&'static str>) -> (String, Arc<Mutex<Vec<String>>>, Arc<AtomicUsize>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/api/webhooks/123456/token", listener.local_addr().unwrap());
    let bodies = Arc::new(Mutex::new(Vec::new()));
    let hits = Arc::new(AtomicUsize::new(0));
    let (b, h) = (bodies.clone(), hits.clone());
    tokio::spawn(async move {
        let mut responses = responses.into_iter();
        while let Ok((mut socket, _)) = listener.accept().await {
            let n = h.fetch_add(1, Ordering::SeqCst);
            let mut raw = Vec::new();
            let mut buf = [0u8; 4096];
            // Read the head, then Content-Length bytes.
            loop {
                let read = socket.read(&mut buf).await.unwrap_or(0);
                if read == 0 {
                    break;
                }
                raw.extend_from_slice(&buf[..read]);
                if let Some(split) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                    let head = String::from_utf8_lossy(&raw[..split]).to_lowercase();
                    let len: usize = head.lines().find_map(|l| l.strip_prefix("content-length:")).and_then(|v| v.trim().parse().ok()).unwrap_or(0);
                    if raw.len() >= split + 4 + len {
                        b.lock().unwrap().push(String::from_utf8_lossy(&raw[split + 4..]).into_owned());
                        break;
                    }
                }
            }
            match responses.next() {
                Some("hang") => {
                    tokio::time::sleep(Duration::from_secs(5)).await;
                }
                Some(response) => {
                    let _ = socket.write_all(response.as_bytes()).await;
                }
                None => {
                    let _ = socket.write_all(b"HTTP/1.1 204 No Content\r\n\r\n").await;
                }
            }
            let _ = n;
        }
    });
    (url, bodies, hits)
}

fn quick() -> Backoff {
    Backoff { attempts: 4, base: Duration::from_millis(20), max_wait: Duration::from_millis(300), timeout: Duration::from_millis(500) }
}

fn sample(kind: &str, severity: Severity) -> Event {
    let category = kind.split('.').next().unwrap();
    Event::new(category, kind, severity, format!("S24: {kind}")).device("s24", "S24").meta("model", "Galaxy S24")
}

#[test]
fn webhook_urls_are_checked_without_echoing_them() {
    let good = "https://discord.com/api/webhooks/123456789012345678/AbCdEfGhIjKlMnOpQrStUvWxYz_-0123456789";
    assert!(validate_webhook(good).is_ok());
    assert!(validate_webhook(&good.replace("discord.com/api", "discord.com/api/v10")).is_ok());
    for bad in [
        "http://discord.com/api/webhooks/123456789/AbCdEfGhIjKlMnOpQrStUvWxYz",
        "https://evil.example/api/webhooks/123456789/AbCdEfGhIjKlMnOpQrStUvWxYz",
        "https://discord.com.evil.example/api/webhooks/123456789/AbCdEfGhIjKlMnOpQrStUvWxYz",
        "https://discord.com/api/webhooks/123456789",
        "https://discord.com/api/webhooks/123456789/AbCdEfGhIjKlMnOpQrStUvWxYz?wait=1",
        "not a url",
    ] {
        let error = validate_webhook(bad).unwrap_err();
        assert!(!error.contains("AbCdEf") && !error.contains("evil"), "{error}");
    }
    assert_eq!(webhook_hint(good).as_deref(), Some("…5678"));
}

#[test]
fn settings_validate_and_never_show_the_url() {
    let s = Settings::default();
    assert!(s.apply(Update { categories: Some(BTreeMap::from([("macro".into(), "loud".into())])), ..Default::default() }).is_err());
    assert!(s.apply(Update { categories: Some(BTreeMap::from([("notification".into(), "info".into())])), ..Default::default() }).is_err());
    assert!(s.apply(Update { cooldown_secs: Some(MAX_COOLDOWN_SECS + 1), ..Default::default() }).is_err());
    assert!(s.apply(Update { webhook_url: Some("https://example.com/hook".into()), ..Default::default() }).is_err());
    let url = "https://discord.com/api/webhooks/123456789012345678/AbCdEfGhIjKlMnOpQrStUvWxYz";
    let next = s
        .apply(Update {
            webhook_url: Some(url.into()),
            categories: Some(BTreeMap::from([("macro".into(), "info".into())])),
            history: Some(Retention { max_events: 1, max_days: 99_999 }),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(next.webhook_url, url);
    assert_eq!(next.history, Retention { max_events: events::MIN_MAX_EVENTS, max_days: events::MAX_MAX_DAYS });
    assert_eq!(next.categories["device"], "warning", "other categories keep their level");
    let cleared = next.apply(Update { webhook_url: Some("  ".into()), ..Default::default() }).unwrap();
    assert!(cleared.webhook_url.is_empty());
    let public = serde_json::to_string(&public_settings()).unwrap();
    let saved = settings().webhook_url;
    assert!(!public.contains("webhookUrl") && (saved.is_empty() || !public.contains(&saved)), "{public}");
}

#[test]
fn rules_pick_events_by_category_level() {
    let mut s = Settings { webhook_url: "https://discord.com/api/webhooks/1/x".into(), ..Settings::default() };
    assert!(s.wants(&sample("device.disconnected", Severity::Warning)));
    assert!(!s.wants(&sample("device.connected", Severity::Info)), "routine events stay quiet by default");
    assert!(s.wants(&sample("macro.failed", Severity::Error)));
    assert!(!s.wants(&sample("macro.completed", Severity::Info)));
    assert!(!s.wants(&sample("scrcpy.failed", Severity::Error)), "off by default");
    assert!(!s.wants(&sample("notification.failed", Severity::Critical)), "never about itself");
    s.categories.insert("macro".into(), "info".into());
    assert!(s.wants(&sample("macro.completed", Severity::Info)));
    // Offline rule: drops wait for the long-outage event; its end is sent.
    s.offline_alert_mins = 10;
    assert!(!s.wants(&sample("device.disconnected", Severity::Warning)));
    assert!(s.wants(&sample("device.offline_long", Severity::Warning)));
    assert!(!s.wants(&sample("device.reconnected", Severity::Info)), "a short drop's return stays quiet");
    assert!(s.wants(&sample("device.reconnected", Severity::Info).meta("alerted", true)));
    assert!(s.apply(Update { offline_alert_mins: Some(MAX_OFFLINE_ALERT_MINS + 1), ..Default::default() }).is_err());
    // Health alarms: sent by default, also for settings saved before they existed, and with their end.
    s.categories.remove("health");
    assert!(s.wants(&sample("health.battery_hot", Severity::Warning)));
    let cooled = sample("health.battery_cooled", Severity::Info).meta("alerted", true);
    assert!(s.wants(&cooled) && !s.wants(&sample("health.battery_cooled", Severity::Info)));
    s.categories.insert("health".into(), "error".into());
    assert!(!s.wants(&cooled), "its start was not sent either");
    s.enabled = false;
    assert!(!s.active(Channel::Discord) && s.complete(Channel::Discord));
}

#[test]
fn quiet_hours_hold_back_all_but_the_serious() {
    let night = QuietHours { enabled: true, ..QuietHours::default() };
    let at = |h: u32, m: u32| h * 60 + m;
    let warning = sample("macro.failed", Severity::Error);
    for (minute, held) in [(at(21, 59), false), (at(22, 0), true), (at(23, 59), true), (at(0, 0), true), (at(6, 59), true), (at(7, 0), false), (at(12, 0), false)] {
        assert_eq!(night.holds(&warning, minute), held, "{minute}");
    }
    assert!(!night.holds(&sample("system.panic", Severity::Critical), at(3, 0)), "critical events still go out");
    let day = QuietHours { start: "09:00".into(), end: "17:30".into(), allow: "error".into(), ..night.clone() };
    assert!(day.holds(&sample("a.b", Severity::Warning), at(17, 29)) && !day.holds(&warning, at(12, 0)) && !day.holds(&warning, at(17, 30)));
    let silent = QuietHours { allow: "off".into(), ..night.clone() };
    assert!(silent.holds(&sample("system.panic", Severity::Critical), at(3, 0)));
    assert!(!QuietHours::default().holds(&warning, at(3, 0)), "off by default");
    let set = |start: &str, end: &str, allow: &str| Settings::default().apply(Update { quiet_hours: Some(QuietHours { enabled: true, start: start.into(), end: end.into(), allow: allow.into() }), ..Default::default() });
    assert!(set("22:30", "06:15", "warning").is_ok());
    for (start, end, allow) in [("24:00", "07:00", "off"), ("7:00", "08:00", "off"), ("22:00", "22:00", "off"), ("22:00", "07:00", "loud"), ("", "07:00", "off")] {
        assert!(set(start, end, allow).is_err(), "{start} {end} {allow}");
    }
}

/// Settings from before the other channels and quiet hours existed.
#[test]
fn an_older_settings_file_is_read_and_keeps_its_choices() {
    let old = r#"{"enabled":true,"webhookUrl":"","categories":{"macro":"info","device":"off"},"detail":"brief","cooldownSecs":30,"offlineAlertMins":5,"history":{"maxEvents":500,"maxDays":7}}"#;
    let s: Settings = serde_json::from_str(old).unwrap();
    assert_eq!((s.cooldown_secs, s.detail.as_str(), s.categories["device"].as_str()), (30, "brief", "off"));
    assert_eq!((s.channels.clone(), s.quiet_hours.clone(), s.health.clone()), (Channels::default(), QuietHours::default(), Thresholds::default()));
    assert!(s.wants(&sample("health.battery_low", Severity::Warning)) && !s.wants(&sample("device.offline_long", Severity::Warning)));
    // And what is written now can be read by the older version, which ignores fields it does not know.
    let written = serde_json::to_value(&s).unwrap();
    for key in ["enabled", "webhookUrl", "categories", "detail", "cooldownSecs", "offlineAlertMins", "history"] {
        assert!(written.get(key).is_some(), "{key}");
    }
}

/// Answers every request with 200 and keeps all of it, headers included.
async fn recording_server() -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let keep = seen.clone();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let mut raw = Vec::new();
            let mut buf = [0u8; 4096];
            while let Ok(read @ 1..) = socket.read(&mut buf).await {
                raw.extend_from_slice(&buf[..read]);
                let text = String::from_utf8_lossy(&raw).into_owned();
                let Some((head, body)) = text.split_once("\r\n\r\n") else { continue };
                let length: usize = head.lines().find_map(|l| l.strip_prefix("Content-Length: ")).and_then(|v| v.parse().ok()).unwrap_or(0);
                if body.len() >= length {
                    keep.lock().unwrap().push(text);
                    break;
                }
            }
            let _ = socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}").await;
        }
    });
    (url, seen)
}

#[tokio::test]
async fn each_channel_sends_what_its_service_expects() {
    let (url, seen) = recording_server().await;
    let s = Settings::default()
        .apply(Update {
            channels: Some(ChannelsUpdate {
                webhook: Some(WebhookUpdate { url: Some(format!("{url}/hook?key=1")), secret: Some("s3cret".into()), ..Default::default() }),
                ntfy: Some(NtfyUpdate { server: Some(url.clone()), topic: Some("phones".into()), token: Some("tk_abc".into()), ..Default::default() }),
                telegram: Some(TelegramUpdate { bot_token: Some("123456789:AAEhBOweik6ad9r_QXMENQjcrGbqCr4K-bc".into()), chat_id: Some("42".into()), ..Default::default() }),
                browsers: Some(BrowsersUpdate { enabled: Some(false) }),
            }),
            ..Default::default()
        })
        .unwrap();
    assert!([Channel::Webhook, Channel::Ntfy, Channel::Telegram].into_iter().all(|c| s.active(c)) && !s.active(Channel::Discord) && !s.active(Channel::Browsers));
    let batch = [sample("macro.failed", Severity::Error)];
    for channel in [Channel::Webhook, Channel::Ntfy] {
        for (result, count) in send(channel, &s, &batch, "pc", &quick()).await {
            assert_eq!((result, count), (Ok(()), 1), "{channel:?}");
        }
    }
    channels::send_telegram(&url, &s.channels.telegram, &batch, "full", "pc", &quick()).await.unwrap();
    let seen = seen.lock().unwrap();
    assert!(seen[0].starts_with("POST /hook?key=1 HTTP/1.1\r\n") && seen[0].contains("\r\nX-ADBoard-Signature: sha256="));
    assert!(seen[1].starts_with("POST / HTTP/1.1\r\n") && seen[1].contains("\r\nAuthorization: Bearer tk_abc\r\n") && seen[1].contains(r#""topic":"phones""#));
    assert!(seen[2].starts_with("POST /bot123456789:AAEhBOweik6ad9r_QXMENQjcrGbqCr4K-bc/sendMessage HTTP/1.1\r\n") && seen[2].contains(r#""chat_id":"42""#));
}

/// What the page and the log may see of a channel: never an address with a key, a token, a topic or a secret.
#[test]
fn no_channel_shows_what_it_was_given() {
    let s = Settings::default()
        .apply(Update {
            webhook_url: Some("https://discord.com/api/webhooks/123456789012345678/discord-token-abcdefghijklmnopqrstuvwxyz".into()),
            channels: Some(ChannelsUpdate {
                webhook: Some(WebhookUpdate {
                    url: Some("https://hooks.example.com/in/very-secret-path?key=url-key".into()),
                    secret: Some("sign-me-please".into()),
                    headers: Some(vec![HeaderUpdate { name: "X-Key".into(), value: Some("header-secret".into()) }]),
                    ..Default::default()
                }),
                ntfy: Some(NtfyUpdate { server: Some("https://ntfy.example.com".into()), topic: Some("hidden-topic-1234".into()), token: Some("tk_hidden".into()), ..Default::default() }),
                telegram: Some(TelegramUpdate { bot_token: Some("123456789:AAEhBOweik6ad9r_QXMENQjcrGbqCr4K-bc".into()), chat_id: Some("987654321".into()), ..Default::default() }),
                ..Default::default()
            }),
            ..Default::default()
        })
        .unwrap();
    let shown = json!(s.channels.public()).to_string();
    assert!(shown.contains("hooks.example.com") && shown.contains("X-Key"), "{shown}");
    for secret in ["very-secret-path", "url-key", "sign-me-please", "header-secret", "hidden-topic", "tk_hidden", "AAEhBOweik6", "123456789", "987654321", "discord-token"] {
        assert!(!shown.contains(secret), "{secret} can be seen");
    }
}

#[tokio::test]
async fn a_refusal_is_explained_without_the_secret() {
    let (url, _, _) = mock_server(vec!["HTTP/1.1 401 Unauthorized\r\nContent-Length: 2\r\n\r\n{}", "HTTP/1.1 400 Bad Request\r\nContent-Length: 47\r\n\r\n{\"ok\":false,\"description\":\"chat not found\"}    "]).await;
    let base = url.split("/api/").next().unwrap().to_string();
    let telegram = Settings::default()
        .apply(Update { channels: Some(ChannelsUpdate { telegram: Some(TelegramUpdate { bot_token: Some("123456789:AAEhBOweik6ad9r_QXMENQjcrGbqCr4K-bc".into()), chat_id: Some("42".into()), ..Default::default() }), ..Default::default() }), ..Default::default() })
        .unwrap()
        .channels
        .telegram;
    let batch = [sample("macro.failed", Severity::Error)];
    for expected in ["does not know this bot token", "does not find that chat"] {
        let error = channels::send_telegram(&base, &telegram, &batch, "full", "pc", &quick()).await.unwrap_err();
        assert!(error.contains(expected) && !error.contains("AAEh"), "{error}");
    }
}

#[test]
fn embeds_are_readable_bounded_and_ping_no_one() {
    let mut long = sample("macro.failed", Severity::Error).run("run-1").meta("macro", "Farm @everyone").meta("durationSeconds", 125u64);
    long.detail = Some("x".repeat(5000));
    let payloads = discord_payloads(&vec![long.clone(); 25], "full", "pc");
    assert!(payloads.len() >= 3);
    for p in &payloads {
        assert_eq!(p["allowed_mentions"]["parse"], json!([]));
        let embeds = p["embeds"].as_array().unwrap();
        assert!(embeds.len() <= MAX_EMBEDS);
        assert!(embeds.iter().map(embed_size).sum::<usize>() <= 6000);
    }
    let e = &payloads[0]["embeds"][0];
    assert_eq!(e["title"], "S24: macro.failed");
    assert_eq!(e["color"], 0xe74c3c);
    assert_eq!(e["fields"][0]["value"], "S24 (Galaxy S24)");
    assert_eq!(e["fields"][1]["value"], "Farm @everyone");
    assert!(e["fields"].as_array().unwrap().iter().any(|f| f["name"] == "Duration" && f["value"] == "2 min"));
    let brief = discord_payloads(&[long], "brief", "pc");
    assert!(brief[0]["embeds"][0].get("description").is_none());
    assert_eq!(iso_time(0), "1970-01-01T00:00:00.000Z");
    assert_eq!(iso_time(1_792_906_636_769), "2026-10-25T05:37:16.769Z");
}

#[tokio::test]
async fn delivers_and_retries_rate_limits_and_outages() {
    let (url, bodies, hits) = mock_server(vec![
        "HTTP/1.1 429 Too Many Requests\r\nContent-Type: application/json\r\nContent-Length: 20\r\n\r\n{\"retry_after\":0.05}",
        "HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\n\r\n",
        "HTTP/1.1 204 No Content\r\n\r\n",
    ])
    .await;
    let payload = discord_payloads(&[sample("device.disconnected", Severity::Warning)], "full", "pc").remove(0);
    deliver_discord(&url, &payload, &quick()).await.unwrap();
    assert_eq!(hits.load(Ordering::SeqCst), 3);
    let sent: Value = serde_json::from_str(&bodies.lock().unwrap()[2]).unwrap();
    assert_eq!(sent["embeds"][0]["title"], "S24: device.disconnected");
}

#[tokio::test]
async fn gives_up_cleanly_and_never_names_the_url() {
    // Deleted webhook: no retry.
    let (url, _, hits) = mock_server(vec!["HTTP/1.1 404 Not Found\r\nContent-Length: 2\r\n\r\n{}"]).await;
    let payload = json!({ "embeds": [] });
    let error = deliver_discord(&url, &payload, &quick()).await.unwrap_err();
    assert!(error.contains("deleted"), "{error}");
    assert_eq!(hits.load(Ordering::SeqCst), 1);
    // Discord down for good: bounded attempts.
    let (url, _, hits) = mock_server(vec!["HTTP/1.1 502 Bad Gateway\r\n\r\n"; 4]).await;
    let error = deliver_discord(&url, &payload, &quick()).await.unwrap_err();
    assert_eq!(hits.load(Ordering::SeqCst), 4);
    assert!(error.contains("gave up after 4 attempts") && !error.contains("token"), "{error}");
    // No answer at all: the timeout ends each try.
    let (url, _, _) = mock_server(vec!["hang", "hang"]).await;
    let started = std::time::Instant::now();
    let error = deliver_discord(&url, &payload, &Backoff { attempts: 2, ..quick() }).await.unwrap_err();
    assert!(error.contains("did not answer"), "{error}");
    assert!(started.elapsed() < Duration::from_secs(3));
    // Nothing listening.
    let error = deliver_discord("http://127.0.0.1:9/api/webhooks/1/secret-token", &payload, &Backoff { attempts: 1, ..quick() }).await.unwrap_err();
    assert!(!error.contains("secret-token"), "{error}");
}

#[test]
fn chunked_answers_and_retry_headers() {
    let raw = b"HTTP/1.1 429 Too Many Requests\r\nTransfer-Encoding: chunked\r\nRetry-After: 3\r\n\r\n6\r\n{\"a\":1\r\n1\r\n}\r\n0\r\n\r\n";
    let reply = parse_reply(raw).unwrap();
    assert_eq!((reply.status, reply.retry_after_ms, reply.body.as_str()), (429, Some(3000), "{\"a\":1}"));
    let reply = parse_reply(b"HTTP/1.1 429 X\r\nX-RateLimit-Reset-After: 0.25\r\n\r\n{\"retry_after\": 1.5}").unwrap();
    assert_eq!(reply.retry_after_ms, Some(1500), "Discord's JSON wins");
}

#[tokio::test]
async fn queued_events_respect_rules_and_cooldowns_without_blocking() {
    // Drive offer() against a private queue to check the rules end to end.
    let (url, bodies, _) = mock_server(vec![]).await;
    let n = notifier();
    let (tx, mut rx) = tokio::sync::mpsc::channel::<Event>(QUEUE);
    let _ = n.queues.set(HashMap::from([(Channel::Discord, tx)]));
    {
        let mut s = n.settings.write().unwrap();
        s.webhook_url = url.clone();
        s.cooldown_secs = 3600;
    }
    let mut next_id = 1_000_000;
    let mut offer_new = |e: Event| {
        next_id += 1;
        offer(&Event { id: next_id, ..e });
    };
    offer_new(sample("device.disconnected", Severity::Warning));
    offer_new(sample("device.disconnected", Severity::Warning)); // cooldown
    offer_new(sample("device.disconnected", Severity::Warning)); // cooldown
    offer_new(sample("device.connected", Severity::Info)); // below the level
    offer_new(sample("macro.failed", Severity::Error));
    offer_new(Event { device_id: Some("s23".into()), ..sample("device.disconnected", Severity::Warning) }); // other phone
    // Other tests may record into the same global meanwhile; count ours.
    let mut got = Vec::new();
    while let Ok(e) = rx.try_recv() {
        if e.summary.starts_with("S24: ") {
            got.push((e.kind.clone(), e.device_id.clone()));
        }
    }
    assert_eq!(got.len(), 3, "{got:?}");
    assert!(status_of(Channel::Discord).suppressed >= 2);
    // Deliver what was queued.
    let batch: Vec<Event> = vec![sample("macro.failed", Severity::Error)];
    for payload in discord_payloads(&batch, "full", "pc") {
        deliver_discord(&url, &payload, &quick()).await.unwrap();
    }
    assert_eq!(bodies.lock().unwrap().len(), 1);
}

/* ------------------------------ pictures ------------------------------ */

fn noise(side: u32) -> Vec<u8> {
    let mut seed = 7u32;
    let pixels = (0..side * side * 3).map(|_| {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 24) as u8
    });
    crate::imaging::encode_png(&crate::ocr::RgbImage { width: side, height: side, pixels: pixels.collect() }).unwrap()
}

#[tokio::test]
async fn a_picture_goes_to_discord_as_an_attachment() {
    let file = std::env::temp_dir().join(format!("adboard-shot-{}.png", uuid::Uuid::new_v4().simple()));
    std::fs::write(&file, noise(400)).unwrap();
    let event = sample("macro.screenshot", Severity::Info).run("run-7").detail("@everyone level 7").meta("macro", "Farm").meta("tag", "S24 é").meta("step", "Reward").meta("path", "Screenshots/R5/S24 é.png");
    let shot = |file: &std::path::Path| shots::Shot { id: "shot-1".into(), file: file.to_path_buf(), event: event.clone() };
    let (url, bodies, hits) = mock_server(vec!["HTTP/1.1 429 Too Many Requests\r\nRetry-After: 0.01\r\n\r\n", "HTTP/1.1 503 Busy\r\n\r\n"]).await;
    shots::deliver(&url, &shot(&file), "PC", 1 << 20, &quick()).await.unwrap();
    assert_eq!(hits.load(Ordering::SeqCst), 3, "a rate limit and a server error are tried again");
    let body = bodies.lock().unwrap()[2].clone();
    let json = body.split("\r\n\r\n").nth(1).unwrap().split("\r\n--").next().unwrap();
    let payload: Value = serde_json::from_str(json).unwrap();
    assert_eq!(payload["allowed_mentions"], json!({ "parse": [] }));
    let embed = &payload["embeds"][0];
    assert_eq!((&embed["image"]["url"], &embed["description"]), (&json!("attachment://S24__.png"), &json!("@everyone level 7")));
    let fields = embed["fields"].to_string();
    assert!(["S24 (Galaxy S24)", "Farm", "Reward", "run-7", "Screenshots/R5/S24 é.png"].iter().all(|t| fields.contains(t)), "{fields}");
    assert!(body.contains("name=\"payload_json\"") && body.contains("name=\"files[0]\"; filename=\"S24__.png\"\r\nContent-Type: image/png") && body.contains("PNG"));

    // Too large: a smaller copy goes, the file stays as it is.
    let before = std::fs::read(&file).unwrap();
    let (url, bodies, _) = mock_server(vec![]).await;
    shots::deliver(&url, &shot(&file), "PC", 200_000, &quick()).await.unwrap();
    // The mock keeps the body as text, which is never shorter than its bytes.
    let sent = bodies.lock().unwrap()[0].clone();
    assert!(sent.contains("PNG") && sent.len() < before.len(), "{} of {}", sent.len(), before.len());
    assert_eq!(std::fs::read(&file).unwrap(), before);

    // Refused, and gone: said without the address.
    let (url, _, hits) = mock_server(vec!["HTTP/1.1 413 Too Large\r\n\r\n"]).await;
    let refused = shots::deliver(&url, &shot(&file), "PC", 1 << 20, &quick()).await.unwrap_err();
    assert!(refused.contains("too large") && !refused.contains("token") && hits.load(Ordering::SeqCst) == 1, "{refused}");
    std::fs::remove_file(&file).unwrap();
    assert!(shots::deliver(&url, &shot(&file), "PC", 1 << 20, &quick()).await.unwrap_err().contains("no longer"));
}

#[test]
fn a_saved_picture_is_no_alert_but_a_failed_one_is() {
    let mut s = Settings { webhook_url: "https://discord.com/api/webhooks/1/x".into(), ..Settings::default() };
    s.categories.insert("macro".into(), "info".into());
    assert!(!s.wants(&sample("macro.screenshot", Severity::Info)), "it goes by its step's own settings");
    assert!(s.wants(&sample("macro.screenshot", Severity::Warning)));
}
