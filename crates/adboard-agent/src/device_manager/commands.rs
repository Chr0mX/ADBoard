//! Device operations: the command fan-out to local and remote phones, per-phone commands, display size, and gestures.

use super::*;

impl AppState {
    pub async fn handle_command(
        &self,
        request: DeviceCommandRequest,
    ) -> Result<DeviceCommandResponse, String> {
        // Someone changing the sound by hand ends the repeating Quiet cycle.
        if request.op.trim() == "mute" {
            crate::quiet_cycle::manual_change();
        }
        self.run_command(request).await
    }

    /// The command fan-out itself; the Quiet cycle calls this directly so its own
    /// mute calls do not count as a manual change.
    pub async fn run_command(
        &self,
        request: DeviceCommandRequest,
    ) -> Result<DeviceCommandResponse, String> {
        let op = request.op.trim().to_string();
        if op.is_empty() {
            return Err("missing operation".into());
        }
        let devices = if op == "reconnect" || op == "restartAdb" {
            self.resolve_known(&request.target_ids).await?
        } else {
            self.resolve_targets(&request.target_ids).await?
        };
        if devices.is_empty() {
            return Err("no targets for command".into());
        }

        let local_serials = self.local_serial_set().await;
        let mut local_group = Vec::new();
        let mut by_remote: HashMap<String, Vec<Device>> = HashMap::new();
        for device in devices {
            if local_serials.contains(&device.serial) {
                local_group.push(device);
            } else {
                by_remote
                    .entry(device.effective_host_id().to_string())
                    .or_default()
                    .push(device);
            }
        }

        let command = &request;
        let op = &op;
        // A phone and its virtual displays can all be targets. What the phone itself does (restart, uninstall, mute) is
        // done once and reported for each of them.
        let (run, stands_for) = if virtual_display::is_for_the_phone(op, command.arg.as_deref()) {
            once_per_phone(&local_group)
        } else {
            (local_group.clone(), (0..local_group.len()).collect())
        };
        let local_run = fanout::fan_out(run, fanout::DEFAULT_LIMIT, |device| async move {
            self.command_one(&device, op, command.arg.as_deref(), command.arg2.as_deref())
                .await
        });
        let remote_run = fanout::fan_out_remote(
            by_remote,
            |host_id, group| {
                let forwarded = DeviceCommandRequest {
                    target_ids: group.iter().map(|d| d.id.clone()).collect(),
                    op: op.clone(),
                    arg: command.arg.clone(),
                    arg2: command.arg2.clone(),
                };
                async move {
                    if self.role() != Role::Controller {
                        return Err(format!("cannot reach remote host {host_id}"));
                    }
                    self.proxy_command_http(&host_id, &forwarded).await
                }
            },
            |device, error| op_error(device, error.to_string()),
        );
        let (done, remote) = tokio::join!(local_run, remote_run);
        let mut results: Vec<DeviceOpResult> = local_group
            .iter()
            .zip(stands_for)
            .map(|(device, i)| DeviceOpResult {
                device_id: device.id.clone(),
                device_name: device.name.clone(),
                ..done[i].clone()
            })
            .collect();
        results.extend(remote);
        self.inner.recordings.note(op, &results);

        Ok(DeviceCommandResponse {
            id: format!("cmd-{}", uuid::Uuid::new_v4()),
            op: op.clone(),
            results,
        })
    }

    /// Run `op` for one target. A virtual display's operation goes to its phone, to the display, or is refused
    /// ([`virtual_display::route`]); the answer always carries the target that was asked.
    pub(super) async fn command_one(
        &self,
        device: &Device,
        op: &str,
        arg: Option<&str>,
        arg2: Option<&str>,
    ) -> DeviceOpResult {
        let on_phone = || Device {
            serial: virtual_display::phone_serial(&device.serial).to_string(),
            ..device.clone()
        };
        match virtual_display::route(&device.serial, op, arg) {
            Route::Direct => self.run_one(device, None, op, arg, arg2).await,
            Route::Phone => self.run_one(&on_phone(), None, op, arg, arg2).await,
            Route::OnDisplay => {
                let id = self.inner.sessions.virtual_display_id(&device.serial).await;
                // The mock fleet has no Android displays, so no number either.
                if id.is_none() && self.inner.adb_path.is_some() {
                    return op_error(device, virtual_display::ID_UNKNOWN);
                }
                self.run_one(&on_phone(), id, op, arg, arg2).await
            }
            Route::Refused(why) => op_error(device, why),
        }
    }

    /// `display`: the virtual display on `device` to act on, for the few operations that have one.
    async fn run_one(
        &self,
        device: &Device,
        display: Option<u32>,
        op: &str,
        arg: Option<&str>,
        arg2: Option<&str>,
    ) -> DeviceOpResult {
        if op == "reconnect" {
            return match self.restart_session(&device.serial).await {
                Ok(session) => op_ok(device, session.note),
                Err(error) => op_error(device, error),
            };
        }
        // iPhones have no adb: only touch gestures, typing and the device info are answered here.
        // Everything else is an Android feature (apps, files, shell, screen size, power) and says so.
        if device.platform == adboard_protocol::Platform::Ios {
            match op {
                "info" => {
                    return op_ok(
                        device,
                        format!(
                            "model: {}\nios: {}\nserial: {}\nlevel: {}",
                            device.model,
                            device.android_version,
                            device.serial,
                            device.battery.map(|n| n.to_string()).unwrap_or_default(),
                        ),
                    )
                }
                "tap" | "swipe" | "longPress" => {}
                "text" if self.inner.ios.handle(&device.serial).is_some() => {
                    let text = arg.unwrap_or("");
                    if text.is_empty() {
                        return op_error(device, "missing text");
                    }
                    return match self.inner.sessions.inject_text(&device.serial, text).await {
                        Ok(()) => op_ok(device, "typed".into()),
                        Err(error) => op_error(device, error),
                    };
                }
                // Made on the ADBoard computer from the phone's picture (files go to the Files folder).
                "screenshot" | "recordStart" | "recordStop" | "rotate" if self.inner.ios.handle(&device.serial).is_some() => {
                    let ios = &self.inner.ios;
                    let root = crate::device_ops::files_root();
                    let result = match op {
                        "screenshot" => ios.screenshot(&device.serial, &root).await,
                        "recordStart" => ios.record_start(&device.serial, &root).await.map(|rel| format!("Recording on this computer: {rel}")),
                        "recordStop" => ios.record_stop(&device.serial).await,
                        _ => ios.rotate(&device.serial).await.map(|o| format!("rotated ({o})")),
                    };
                    return match result {
                        Ok(output) => op_ok(device, output),
                        Err(error) => op_error(device, error),
                    };
                }
                // The mock iPhone (no adb, no real phone) answers like the mock Android phones.
                "screenshot" | "recordStart" | "recordStop" | "rotate" if self.inner.adb_path.is_none() => {}
                "forcePortrait" => return op_error(device, crate::force_portrait::ANDROID_ONLY),
                _ => return op_error(device, format!("\"{op}\" is not available for iPhones")),
            }
        }
        if op == "deviceInfo" {
            let info = match &self.inner.adb_path {
                Some(adb) => crate::device_info::collect(adb, &device.serial, arg == Some("full")).await,
                None => crate::device_info::mock_info(device),
            };
            return match serde_json::to_string(&info) {
                Ok(json) => op_ok(device, json),
                Err(error) => op_error(device, error.to_string()),
            };
        }
        if op == "displaySize" {
            crate::device_info::forget(&device.serial);
            return self.apply_display_size(device, arg).await;
        }
        if op == "rotate" {
            return match self.inner.sessions.rotate_device(&device.serial).await {
                Ok(()) => op_ok(device, "rotated".into()),
                // Mock fleet (no adb): the test-pattern stream has no control socket.
                Err(_) if self.inner.adb_path.is_none() => {
                    op_ok(device, "rotated (mock phone)".into())
                }
                Err(error) => op_error(device, error),
            };
        }
        if matches!(op, "tap" | "swipe" | "longPress") {
            return self.gesture(device, op, arg, arg2).await;
        }
        if op == "shizuku" && matches!(arg, Some("install" | "reinstall")) && self.inner.adb_path.is_some() {
            return match self.install_shizuku(&device.serial, arg == Some("reinstall")).await {
                Ok(output) => op_ok(device, output),
                Err(error) => op_error(device, error),
            };
        }
        if op == "diag" {
            return match self.diagnose(device, arg.unwrap_or("runtime"), arg2).await {
                Ok(output) => op_ok(device, output),
                Err(error) => op_error(device, error),
            };
        }
        let Some(adb) = self.inner.adb_path.clone() else {
            return match op {
                "info" => op_ok(
                    device,
                    format!(
                        "model: {}\nandroid: {}\nserial: {}\nram: \nstorage: \nlevel: {}\ntemperature: {}",
                        device.model,
                        device.android_version,
                        device.serial,
                        device.battery.map(|n| n.to_string()).unwrap_or_default(),
                        device
                            .temperature_c
                            .map(|n| format!("{}", (n * 10.0).round() as i32))
                            .unwrap_or_default()
                    ),
                ),
                "mute" => match crate::device_ops::mute_arg(arg) {
                    Ok(want) => {
                        let mut map = mock_muted().lock().unwrap_or_else(|e| e.into_inner());
                        if let Some(on) = want {
                            map.insert(device.serial.clone(), on);
                        }
                        let on = map.get(&device.serial).copied().unwrap_or(false);
                        op_ok(device, if on { "on".into() } else { "off".into() })
                    }
                    Err(error) => op_error(device, error),
                },
                "forcePortrait" => match crate::force_portrait::mock::run(&device.serial, &device.android_version, arg, arg2).await {
                    Ok(output) => op_ok(device, output),
                    Err(error) => op_error(device, error),
                },
                "stayAwake" => match crate::device_ops::stay_awake_arg(arg) {
                    Ok(want) => {
                        let mut map = mock_stay_awake().lock().unwrap_or_else(|e| e.into_inner());
                        if let Some(on) = want {
                            map.insert(device.serial.clone(), on);
                        }
                        let on = map.get(&device.serial).copied().unwrap_or(false);
                        op_ok(device, if on { "on".into() } else { "off".into() })
                    }
                    Err(error) => op_error(device, error),
                },
                "packages" => op_ok(
                    device,
                    {
                        // Mock phones: a few apps the user installed, plus system ones for "all".
                        let user = "package:jp.goodsmile.grandsummonersglobal_android\npackage:org.telegram.messenger\npackage:org.zwanoo.android.speedtest";
                        let system = "package:com.android.settings\npackage:com.android.chrome\npackage:com.google.android.youtube\npackage:com.android.camera";
                        if arg.map(str::trim) == Some("user") { user.to_string() } else { format!("{system}\n{user}") }
                    },
                ),
                "filesDetail" => op_ok(
                    device,
                    "Download\t1\t0\t1790000000\nDCIM\t1\t0\t1790000000\nPictures\t1\t0\t1790000000\nMovies\t1\t0\t1790000000\nScreenshot_2026-09-28-14-08-00-very-long-camera-roll-name.png\t0\t482113\t1790000100\nholiday.mp4\t0\t73400320\t1790000200\nnotes.txt\t0\t1280\t1790000300".into(),
                ),
                "files" => op_ok(
                    device,
                    "Download/\nDCIM/\nPictures/\nMovies/\nAndroid/\nScreenshot_2026-09-28-14-08-00-very-long-camera-roll-name.png\n".into(),
                ),
                "recordStart" => op_ok(device, format!("/sdcard/Movies/adboard-{}.mp4 (mock phone)", adboard_protocol::now_ms())),
                "recordStop" => op_ok(device, "recording stopped (mock phone)".into()),
                // Mock phones "open" and remove apps so those actions can be tried.
                "launch" | "forceStop" | "clearData" | "uninstall" if arg.is_some_and(crate::device_ops::valid_package) => {
                    let did = match op {
                        "launch" => "opened",
                        "forceStop" => "stopped",
                        "clearData" => "cleared",
                        _ => "uninstalled",
                    };
                    op_ok(device, format!("{did} {} (mock phone)", arg.unwrap_or_default()))
                }
                "screenshot" if arg != Some("device") => {
                    match crate::device_ops::write_placeholder_screenshot(
                        &crate::device_ops::files_root(),
                        &device.serial,
                    ) {
                        Ok(rel) => op_ok(device, rel),
                        Err(error) => op_error(device, error),
                    }
                }
                _ => match crate::app_controls::mock::run(&device.serial, op, arg, arg2) {
                    Some(Ok(output)) => op_ok(device, output),
                    Some(Err(error)) => op_error(device, error),
                    None => op_error(device, "adb is not available"),
                },
            };
        };
        match crate::device_ops::run_adb_op(
            &adb,
            &device.serial,
            display,
            op,
            arg,
            arg2,
            &crate::device_ops::files_root(),
        )
        .await
        {
            Ok(output) => op_ok(device, output),
            Err(error) => op_error(device, error),
        }
    }

    /// Install the latest Shizuku-Next. `reinstall` removes the app that is there first; only the person asks for
    /// that, after being told why. A different signing key is reported, never worked around.
    async fn install_shizuku(&self, serial: &str, reinstall: bool) -> Result<String, String> {
        // Downloaded and verified before anything is removed from the phone.
        let (release, path) = crate::shizuku_release::ensure().await?;
        if reinstall {
            let Some(adb) = self.inner.adb_path.clone() else { return Err("adb is not available".into()) };
            let args: Vec<String> = ["-s", serial, "uninstall", crate::app_controls::SHIZUKU_PACKAGE].map(String::from).to_vec();
            crate::device_ops::adb_text(&adb, &args).await.map_err(|e| format!("could not uninstall the existing Shizuku: {e}"))?;
        }
        let result = self.inner.sessions.install_apk(serial, &path).await;
        if result.status == InjectStatus::Error {
            let detail = result.detail.unwrap_or_else(|| "install failed".into());
            return Err(shizuku_install_error(detail));
        }
        let mut done = format!("installed {}", release.apk.tag);
        if let Some(warning) = release.warning {
            done.push_str(&format!(" ({warning})"));
        }
        Ok(done)
    }

    /// Read-only Developer diagnostics for a phone this computer has.
    async fn diagnose(&self, device: &Device, section: &str, filter: Option<&str>) -> Result<String, String> {
        let adb = self.inner.adb_path.clone();
        // A virtual display has its own stream; the rest is its phone's.
        let phone = virtual_display::phone_serial(&device.serial);
        match section {
            "runtime" => {
                let serial = &device.serial;
                let sessions = &self.inner.sessions;
                let launch = sessions.prefs().await.launch();
                let before = sessions.video_hub().source_stats(serial).await;
                let started = std::time::Instant::now();
                tokio::time::sleep(Duration::from_millis(1000)).await;
                let after = sessions.video_hub().source_stats(serial).await;
                let fps = after.frames.saturating_sub(before.frames) as f64 / started.elapsed().as_secs_f64();
                let session = sessions.get_session(serial).await;
                let size = sessions.video_display_size(serial).await;
                let virtual_displays = self.inner.sessions.virtual_displays_of(phone).await.len();
                let phone = match &adb {
                    Some(adb) => crate::diagnostics::runtime(adb, phone).await,
                    None => serde_json::json!({ "adb": { "serial": phone, "state": "mock phone (no adb)" } }),
                };
                let mut out = serde_json::json!({
                    "stream": {
                        "state": session.as_ref().map(|s| s.stream),
                        "backend": session.as_ref().map(|s| s.backend.clone()),
                        "note": session.as_ref().map(|s| s.note.clone()),
                        "serverVersion": self.inner.sessions.scrcpy_server_version(),
                        "codec": "h264",
                        "videoSize": size.map(|(w, h)| format!("{w}x{h}")),
                        "maxSize": launch.max_size,
                        "targetFps": launch.max_fps,
                        "sourceFps": (fps * 10.0).round() / 10.0,
                        "targetBitrate": launch.video_bit_rate,
                        "frames": after.frames,
                        "keyframes": after.keyframes,
                        "viewers": after.subscribers,
                        "virtualDisplays": virtual_displays,
                    }
                });
                if let (Some(out), Some(phone)) = (out.as_object_mut(), phone.as_object()) {
                    out.extend(phone.clone());
                }
                serde_json::to_string(&out).map_err(|e| e.to_string())
            }
            "getprop" => match &adb {
                Some(adb) => crate::diagnostics::getprop(adb, phone).await,
                None => Ok(format!("[ro.product.model]: [{}]\n[ro.serialno]: [{phone}]", device.model)),
            },
            "logcat" => match &adb {
                Some(adb) => crate::diagnostics::logcat(adb, phone, filter.unwrap_or("I")).await,
                None => Ok("mock phone: no log".into()),
            },
            _ => Err("use runtime, getprop or logcat".into()),
        }
    }

    pub(super) async fn apply_display_size(
        &self,
        device: &Device,
        arg: Option<&str>,
    ) -> DeviceOpResult {
        let spec = arg.unwrap_or("").trim();
        if let Err(error) = adb::display_size_command(spec) {
            return op_error(device, error);
        }
        let Some(adb) = self.inner.adb_path.clone() else {
            return op_error(device, "adb is not available");
        };
        let output = match crate::device_ops::set_display_size(&adb, &device.serial, spec).await {
            Ok(output) => output,
            Err(error) => return op_error(device, error),
        };
        note_display_size_override(
            &mut self
                .inner
                .display_size_overrides
                .lock()
                .unwrap_or_else(|error| error.into_inner()),
            &device.serial,
            spec,
        );
        self.inner
            .resolution_refresh
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .insert(device.serial.clone());
        let session = self.inner.sessions.get_session(&device.serial).await;
        let live = session
            .as_ref()
            .map(|status| {
                matches!(
                    status.stream,
                    StreamState::Streaming | StreamState::Starting | StreamState::Error
                )
            })
            .unwrap_or(false);
        if live {
            if let Err(error) = self.restart_session(&device.serial).await {
                return op_error(
                    device,
                    format!("{output}, but the stream did not restart: {error}"),
                );
            }
        }
        op_ok(device, output)
    }

    /// Best-effort `wm size reset` for phones we resized. Safe if the cable is
    /// already gone — the override flag stays so reconnect can retry.
    pub(super) async fn reset_overridden_display_size(&self, serial: &str) {
        let needs_reset = self
            .inner
            .display_size_overrides
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .contains(serial);
        if !needs_reset {
            return;
        }
        let Some(adb) = self.inner.adb_path.clone() else {
            return;
        };
        match crate::device_ops::set_display_size(&adb, serial, "reset").await {
            Ok(output) => {
                info!(%serial, %output, "reset wm size after disconnect");
                self.inner
                    .display_size_overrides
                    .lock()
                    .unwrap_or_else(|error| error.into_inner())
                    .remove(serial);
                self.inner
                    .resolution_refresh
                    .lock()
                    .unwrap_or_else(|error| error.into_inner())
                    .insert(serial.to_string());
            }
            Err(error) => {
                warn!(
                    %serial,
                    %error,
                    "could not reset wm size; will retry when the phone returns"
                );
            }
        }
    }

    /// Set `wm size` to ADBOARD_CONNECT_DISPLAY_SIZE when a phone comes online.
    pub(super) async fn apply_connect_display_size(&self, serial: &str) {
        let Some(size) = connect_display_size() else {
            return;
        };
        let Some(adb) = self.inner.adb_path.clone() else {
            return;
        };
        match crate::device_ops::set_display_size(&adb, serial, size).await {
            Ok(output) => {
                info!(%serial, %size, %output, "set wm size on connect");
                note_display_size_override(
                    &mut self
                        .inner
                        .display_size_overrides
                        .lock()
                        .unwrap_or_else(|error| error.into_inner()),
                    serial,
                    size,
                );
                self.inner
                    .resolution_refresh
                    .lock()
                    .unwrap_or_else(|error| error.into_inner())
                    .insert(serial.to_string());
            }
            Err(error) => {
                warn!(%serial, %size, %error, "could not set wm size on connect");
            }
        }
    }

    pub(super) async fn gesture(
        &self,
        device: &Device,
        op: &str,
        arg: Option<&str>,
        _arg2: Option<&str>,
    ) -> DeviceOpResult {
        let numbers = parse_fractions(arg.unwrap_or(""));
        let result = match op {
            "tap" if numbers.len() == 2 => {
                let down = self
                    .inner
                    .sessions
                    .inject_normalized(&device.serial, PointerPhase::Down, numbers[0], numbers[1])
                    .await;
                if down.status == InjectStatus::Error {
                    down
                } else {
                    self.inner
                        .sessions
                        .inject_normalized(&device.serial, PointerPhase::Up, numbers[0], numbers[1])
                        .await
                }
            }
            "longPress" if numbers.len() == 2 => {
                let down = self
                    .inner
                    .sessions
                    .inject_normalized(&device.serial, PointerPhase::Down, numbers[0], numbers[1])
                    .await;
                if down.status == InjectStatus::Error {
                    down
                } else {
                    tokio::time::sleep(Duration::from_millis(600)).await;
                    self.inner
                        .sessions
                        .inject_normalized(&device.serial, PointerPhase::Up, numbers[0], numbers[1])
                        .await
                }
            }
            "swipe" if numbers.len() == 4 => {
                let down = self
                    .inner
                    .sessions
                    .inject_normalized(&device.serial, PointerPhase::Down, numbers[0], numbers[1])
                    .await;
                if down.status == InjectStatus::Error {
                    down
                } else {
                    for step in 1..=4 {
                        let t = f64::from(step) / 4.0;
                        let x = numbers[0] + (numbers[2] - numbers[0]) * t;
                        let y = numbers[1] + (numbers[3] - numbers[1]) * t;
                        let moved = self
                            .inner
                            .sessions
                            .inject_normalized(&device.serial, PointerPhase::Move, x, y)
                            .await;
                        if moved.status == InjectStatus::Error {
                            return op_error(
                                device,
                                moved.detail.unwrap_or_else(|| "swipe failed".into()),
                            );
                        }
                    }
                    self.inner
                        .sessions
                        .inject_normalized(&device.serial, PointerPhase::Up, numbers[2], numbers[3])
                        .await
                }
            }
            _ => {
                return op_error(device, "tap and long press need x,y; swipe needs x,y,x2,y2");
            }
        };
        match result.status {
            InjectStatus::Error => op_error(
                device,
                result.detail.unwrap_or_else(|| "gesture failed".into()),
            ),
            _ => op_ok(device, result.detail.unwrap_or_else(|| "ok".into())),
        }
    }

    pub(super) async fn proxy_command_http(
        &self,
        host_id: &str,
        request: &DeviceCommandRequest,
    ) -> Result<Vec<DeviceOpResult>, String> {
        let Some(base) = self.inner.mesh.http_base(host_id).await else {
            return Err(format!("agent {host_id} has no http_base"));
        };
        let url = format!("{}/api/device/command", base.trim_end_matches('/'));
        let body = serde_json::to_vec(request).map_err(|e| e.to_string())?;
        // An install can download the APK and then move it to the phone: give it the transfer limit.
        let slow = request.op.trim() == "shizuku";
        let (status, text) = http_post_slow(
            slow,
            &url,
            &[
                ("Content-Type", "application/json"),
                ("x-adboard-token", self.api_token()),
            ],
            &body,
        )
        .await?;
        if !(200..300).contains(&status) {
            return Err(if text.trim().is_empty() {
                format!("command proxy HTTP {status}")
            } else {
                text
            });
        }
        let response: DeviceCommandResponse =
            serde_json::from_str(&text).map_err(|e| format!("command proxy JSON: {e}"))?;
        Ok(response.results)
    }
}

/// Turn adb's signature refusal into one the page recognises and explains.
pub(super) fn shizuku_install_error(detail: String) -> String {
    if detail.contains("INSTALL_FAILED_UPDATE_INCOMPATIBLE") {
        format!("SIGNATURE_MISMATCH: the installed Shizuku is signed with a different key. {detail}")
    } else {
        detail
    }
}

#[cfg(test)]
mod signature_tests {
    #[test]
    fn only_a_signature_refusal_is_marked() {
        let refused = super::shizuku_install_error("Failure [INSTALL_FAILED_UPDATE_INCOMPATIBLE: signatures do not match]".into());
        assert!(refused.starts_with("SIGNATURE_MISMATCH:"));
        assert_eq!(super::shizuku_install_error("Failure [INSTALL_FAILED_INSUFFICIENT_STORAGE]".into()), "Failure [INSTALL_FAILED_INSUFFICIENT_STORAGE]");
    }
}
