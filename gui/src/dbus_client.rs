//! The D-Bus client, on its own tokio runtime. Commands go to it over a tokio
//! mpsc channel; updates come back over a standard mpsc channel and wake the
//! egui repaint loop via `wake`.

use std::sync::{Arc, mpsc as std_mpsc};
use std::time::Duration;

use futures_util::StreamExt;
use shared::dbus::VariantMap;
use tokio::sync::mpsc;
use zbus::{OwnedVariant, Variant};

#[allow(dead_code)]
mod proxies {
    include!(concat!(env!("OUT_DIR"), "/proxies.rs"));
}
use proxies::{Daemon1Proxy, Devices1Proxy, Effects1Proxy};

pub type CmdTx = mpsc::UnboundedSender<GuiCommand>;
pub type WakeFn = Arc<dyn Fn() + Send + Sync>;

#[derive(Debug)]
pub enum GuiCommand {
    SetEnabled {
        id: String,
        on: bool,
    },
    SetParam {
        id: String,
        key: String,
        value: OwnedVariant,
    },
    /// Master passthrough: bypass all effects (`on = true`) or restore them.
    SetBypass {
        on: bool,
    },
    SelectCamera {
        id: String,
    },
    /// Fire a one-shot emoji burst (a `shared::dbus::REACTION_IDS` id).
    TriggerReaction {
        id: String,
    },
    /// Switch inference execution provider ("auto" | "cpu" | "npu").
    SetInferenceProvider(String),
    /// Forget recorded NPU failures and reload the models.
    RetryInference,
    /// Start the pipeline again after it stopped or failed.
    Start,
    /// Quit the daemon, then answer `UiUpdate::DaemonQuit` so the GUI closes after it.
    QuitDaemon,
}

/// A physical camera as shown in the camera picker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CameraInfo {
    pub id: String,
    pub name: String,
}

#[derive(Debug)]
pub enum UiUpdate {
    AllState(VariantMap),
    EffectChanged {
        id: String,
        params: VariantMap,
    },
    /// Master passthrough state changed.
    Bypass(bool),
    Status(String),
    InferenceChanged {
        active: String,
        detail: String,
    },
    Capabilities(VariantMap),
    Cameras {
        cameras: Vec<CameraInfo>,
        active: String,
    },
    Disconnected,
    /// The daemon `Quit` call has been made (success or not); the GUI may now close.
    DaemonQuit,
}

fn send_update(update_tx: &std_mpsc::Sender<UiUpdate>, wake: &WakeFn, update: UiUpdate) {
    if update_tx.send(update).is_ok() {
        wake();
    }
}

/// Spawn the D-Bus client on its own thread with its own tokio runtime.
pub fn spawn(
    cmd_rx: mpsc::UnboundedReceiver<GuiCommand>,
    update_tx: std_mpsc::Sender<UiUpdate>,
    wake: WakeFn,
) {
    std::thread::spawn(move || {
        let rt = tokio::runtime::Runtime::new().expect("create tokio runtime");
        rt.block_on(run(cmd_rx, update_tx, wake));
    });
}

async fn run(
    mut cmd_rx: mpsc::UnboundedReceiver<GuiCommand>,
    update_tx: std_mpsc::Sender<UiUpdate>,
    wake: WakeFn,
) {
    loop {
        // Don't D-Bus-activate the daemon if the GUI already asked to quit while disconnected.
        if drain_quit_while_disconnected(&mut cmd_rx, &update_tx, &wake) {
            break;
        }
        match run_once(&mut cmd_rx, &update_tx, &wake).await {
            // Reconnecting would D-Bus-activate the daemon we just asked to quit.
            Ok(()) => break,
            Err(err) => {
                tracing::warn!(%err, "lost connection to vinoopeneffects-daemon, retrying");
                send_update(&update_tx, &wake, UiUpdate::Disconnected);
                let sleep = tokio::time::sleep(Duration::from_secs(2));
                tokio::pin!(sleep);
                loop {
                    tokio::select! {
                        () = &mut sleep => break,
                        cmd = cmd_rx.recv() => match cmd {
                            Some(GuiCommand::QuitDaemon) => {
                                send_update(&update_tx, &wake, UiUpdate::DaemonQuit);
                                return;
                            }
                            None => return,
                            Some(_) => {}
                        }
                    }
                }
            }
        }
    }
}

/// Drain any queued commands while disconnected; returns `true` if the loop
/// should exit (either `QuitDaemon` arrived or the channel closed).
fn drain_quit_while_disconnected(
    cmd_rx: &mut mpsc::UnboundedReceiver<GuiCommand>,
    update_tx: &std_mpsc::Sender<UiUpdate>,
    wake: &WakeFn,
) -> bool {
    loop {
        match cmd_rx.try_recv() {
            Ok(GuiCommand::QuitDaemon) => {
                send_update(update_tx, wake, UiUpdate::DaemonQuit);
                return true;
            }
            Ok(_) => {}
            Err(mpsc::error::TryRecvError::Empty) => return false,
            Err(mpsc::error::TryRecvError::Disconnected) => return true,
        }
    }
}

/// True when the command loop should end.
async fn handle_command(
    cmd: Option<GuiCommand>,
    effects: &Effects1Proxy<'_>,
    daemon: &Daemon1Proxy<'_>,
    devices: &Devices1Proxy<'_>,
    update_tx: &std_mpsc::Sender<UiUpdate>,
    wake: &WakeFn,
) -> bool {
    // Logged, not propagated: a reconnect would re-snapshot and visibly reset the controls.
    match cmd {
        Some(GuiCommand::SetEnabled { id, on }) => {
            if let Err(err) = effects.set_enabled(&id, on).await {
                tracing::warn!(%err, id, "SetEnabled failed");
            }
        }
        Some(GuiCommand::SetParam { id, key, value }) => {
            let value: Variant<'_> = value.into();
            if let Err(err) = effects.set_param(&id, &key, &value).await {
                tracing::warn!(%err, id, key, "SetParam failed");
            }
        }
        Some(GuiCommand::SetBypass { on }) => {
            if let Err(err) = effects.set_bypass(on).await {
                tracing::warn!(%err, on, "SetBypass failed");
            }
        }
        Some(GuiCommand::SelectCamera { id }) => {
            if let Err(err) = devices.select_camera(&id).await {
                tracing::warn!(%err, id, "SelectCamera failed");
            }
        }
        Some(GuiCommand::TriggerReaction { id }) => {
            if let Err(err) = effects.trigger_reaction(&id).await {
                tracing::warn!(%err, id, "TriggerReaction failed");
            }
        }
        Some(GuiCommand::SetInferenceProvider(provider)) => {
            if let Err(err) = daemon.set_inference_provider(&provider).await {
                tracing::warn!(%err, provider, "SetInferenceProvider failed");
            } else {
                push_capabilities(daemon, update_tx, wake).await;
            }
        }
        Some(GuiCommand::RetryInference) => {
            if let Err(err) = daemon.retry_inference().await {
                tracing::warn!(%err, "RetryInference failed");
            } else {
                push_capabilities(daemon, update_tx, wake).await;
            }
        }
        Some(GuiCommand::Start) => {
            if let Err(err) = daemon.start().await {
                tracing::warn!(%err, "Start failed");
            }
        }
        Some(GuiCommand::QuitDaemon) => {
            if let Err(err) = daemon.quit().await {
                tracing::warn!(%err, "Quit failed (daemon may already be gone)");
            }
            send_update(update_tx, wake, UiUpdate::DaemonQuit);
            return true;
        }
        None => return true,
    }
    false
}

async fn run_once(
    cmd_rx: &mut mpsc::UnboundedReceiver<GuiCommand>,
    update_tx: &std_mpsc::Sender<UiUpdate>,
    wake: &WakeFn,
) -> anyhow::Result<()> {
    let conn = zbus::Connection::session().await?;
    let effects = Effects1Proxy::new(&conn).await?;
    let daemon = Daemon1Proxy::new(&conn).await?;
    let devices = Devices1Proxy::new(&conn).await?;

    // Subscribe before taking the initial snapshot so changes during startup aren't missed.
    let mut effect_changed = effects.receive_effect_changed().await?;
    let mut bypass_changed = effects.receive_bypass_changed().await?;
    let mut status_changed = daemon.receive_daemon_status_changed().await?;
    let mut inference_changed = daemon.receive_inference_changed().await?;
    let mut caps_changed = daemon.receive_capabilities_changed().await;
    let mut active_cam_changed = devices.receive_active_camera_changed().await;

    send_update(
        update_tx,
        wake,
        UiUpdate::AllState(effects.get_all_state().await?),
    );
    send_update(
        update_tx,
        wake,
        UiUpdate::Bypass(effects.get_bypass().await?),
    );
    send_update(update_tx, wake, UiUpdate::Status(daemon.status().await?));
    push_capabilities(&daemon, update_tx, wake).await;
    push_cameras(&devices, update_tx, wake).await;

    loop {
        tokio::select! {
            cmd = cmd_rx.recv() => {
                if handle_command(cmd, &effects, &daemon, &devices, update_tx, wake).await {
                    return Ok(());
                }
            }
            signal = effect_changed.next() => {
                let Some(signal) = signal else {
                    return Err(anyhow::anyhow!("EffectChanged signal stream closed"));
                };
                let args = signal.args()?;
                let params: VariantMap = args
                    .params
                    .into_iter()
                    .map(|(k, v)| Ok((k.to_string(), OwnedVariant::try_from(v)?)))
                    .collect::<anyhow::Result<_>>()?;
                send_update(
                    update_tx,
                    wake,
                    UiUpdate::EffectChanged { id: args.id.to_string(), params },
                );
            }
            signal = bypass_changed.next() => {
                let Some(signal) = signal else {
                    return Err(anyhow::anyhow!("BypassChanged signal stream closed"));
                };
                let args = signal.args()?;
                send_update(update_tx, wake, UiUpdate::Bypass(args.on));
            }
            signal = status_changed.next() => {
                let Some(signal) = signal else {
                    return Err(anyhow::anyhow!("StatusChanged signal stream closed"));
                };
                let args = signal.args()?;
                send_update(update_tx, wake, UiUpdate::Status(args.new_status.to_string()));
                push_capabilities(&daemon, update_tx, wake).await;
            }
            signal = inference_changed.next() => {
                let Some(signal) = signal else {
                    return Err(anyhow::anyhow!("InferenceChanged signal stream closed"));
                };
                let args = signal.args()?;
                send_update(
                    update_tx,
                    wake,
                    UiUpdate::InferenceChanged {
                        active: args.active.to_string(),
                        detail: args.detail.to_string(),
                    },
                );
                push_capabilities(&daemon, update_tx, wake).await;
            }
            change = caps_changed.next() => {
                if change.is_none() {
                    return Err(anyhow::anyhow!("Capabilities property stream closed"));
                }
                push_capabilities(&daemon, update_tx, wake).await;
            }
            change = active_cam_changed.next() => {
                if change.is_none() {
                    return Err(anyhow::anyhow!("ActiveCamera property stream closed"));
                }
                push_cameras(&devices, update_tx, wake).await;
            }
        }
    }
}

async fn push_capabilities(
    daemon: &Daemon1Proxy<'_>,
    update_tx: &std_mpsc::Sender<UiUpdate>,
    wake: &WakeFn,
) {
    if let Ok(caps) = daemon.capabilities().await {
        send_update(update_tx, wake, UiUpdate::Capabilities(caps));
    }
}

async fn push_cameras(
    devices: &Devices1Proxy<'_>,
    update_tx: &std_mpsc::Sender<UiUpdate>,
    wake: &WakeFn,
) {
    let Ok(raw) = devices.list_cameras().await else {
        return;
    };
    let active = devices.active_camera().await.unwrap_or_default();
    let cameras = raw
        .into_iter()
        .filter_map(|m| {
            let id = shared::dbus::value_as_string(m.get("id")?)?;
            let name = m
                .get("name")
                .and_then(shared::dbus::value_as_string)
                .unwrap_or_else(|| id.clone());
            Some(CameraInfo { id, name })
        })
        .collect();
    send_update(update_tx, wake, UiUpdate::Cameras { cameras, active });
}
