//! Exactly one supervised socket owner; handles may enqueue commands but cannot receive or close.
use super::framing as codec;
use crate::{Endpoint, HttpMethod, HttpRequest, VendorProfile, duplex::NativeSocket};
use norte_core::realtime::{
    DetailedRealtimeFrame, RealtimeCommand, RealtimeConfig, RealtimeFrame, RealtimeSender,
    RealtimeSession, TurnDetection,
};
use norte_core::{Cancellation, Error, ModelRef, Result};
use std::{sync::Arc, time::Duration};
use tokio::{sync::mpsc, task::JoinHandle};

/// Per-session budgets. A bounded queue of bounded frames has a bounded
/// payload budget per direction (in addition to codec and socket working space).
#[derive(Clone, Copy, Debug)]
pub struct SessionLimits {
    bytes: usize,
    depth: usize,
    deadline: Duration,
}
impl SessionLimits {
    /// Explicit per-message byte cap, queue depth and connect/write timeout.
    ///
    /// # Errors
    /// Refuses zero or excessive budgets before any connection is made.
    pub fn new(bytes: usize, depth: usize, deadline: Duration) -> Result<Self> {
        if !(256..=16 * 1024 * 1024).contains(&bytes)
            || !(1..=1024).contains(&depth)
            || bytes.saturating_mul(depth) > 64 * 1024 * 1024
            || deadline.is_zero()
            || deadline > Duration::from_secs(300)
        {
            return Err(Error::InvalidInput("invalid realtime budgets".into()));
        }
        Ok(Self {
            bytes,
            depth,
            deadline,
        })
    }
}
impl Default for SessionLimits {
    fn default() -> Self {
        Self {
            bytes: 1024 * 1024,
            depth: 16,
            deadline: Duration::from_secs(30),
        }
    }
}
/// Open and configure a native session, validating the provider handshake
/// before giving out its sender. No retries, automatic resumption, detached
/// tasks or HTTP fallbacks. Use a dedicated profile for a Gemini Live host;
/// its WebSocket path is not relative to the Developer REST version prefix.
///
/// # Errors
/// Fails for a configuration the wire cannot encode, missing endpoint,
/// failed upgrade, timeout or a missing protocol acknowledgement.
pub(crate) async fn connect(
    wire: Arc<dyn codec::SocketProtocol>,
    profile: &VendorProfile,
    model: &ModelRef,
    config: &RealtimeConfig,
    limits: SessionLimits,
) -> Result<Box<dyn RealtimeSession>> {
    if model.provider != profile.provider {
        return Err(Error::InvalidInput("realtime provider mismatch".into()));
    }
    wire.validate_profile(profile)?;
    let setup = wire.setup(model, config, limits.bytes)?;
    let path = profile.endpoint_for(model, Endpoint::Realtime)?;
    let request = wire.upgrade(HttpRequest::on(profile, HttpMethod::Get, &path)?, model)?;
    let (mut socket, negotiated) = tokio::time::timeout(limits.deadline, async {
        let mut socket = NativeSocket::connect(request, limits.bytes).await?;
        if wire.initial_ack() {
            ack(
                &mut socket,
                wire.as_ref(),
                codec::HandshakeStage::ServerHello,
                model,
                config.scope.as_deref(),
            )
            .await?;
        }
        socket.send(setup).await?;
        let configured = ack(
            &mut socket,
            wire.as_ref(),
            codec::HandshakeStage::Configured,
            model,
            config.scope.as_deref(),
        )
        .await?;
        Ok::<_, Error>((socket, configured))
    })
    .await
    .map_err(|_| Error::Other("realtime handshake deadline exceeded".into()))??;
    let (commands, mut queued) = mpsc::channel(limits.depth);
    let (events, rx) = mpsc::channel(limits.depth);
    let stop = Cancellation::new();
    let signal = stop.clone();
    let remote = model.clone();
    let namespace = config.scope.clone();
    let reader_wire = wire.clone();
    let worker = tokio::spawn(async move {
        loop {
            if signal.is_cancelled() {
                break;
            }
            tokio::select! {
                ()=signal.cancelled()=>break,
                msg=socket.receive()=>{
                    let Some(msg)=msg? else{return Ok(());};
                    let frame=codec::decode(reader_wire.as_ref(),&msg,&remote,namespace.as_deref())?;
                    events.try_send(frame).map_err(|e|match e {
                        mpsc::error::TrySendError::Full(_)=>Error::LimitExceeded{what:"unconsumed realtime event frames".into(),limit:limits.depth},
                        mpsc::error::TrySendError::Closed(_)=>Error::Cancelled,
                    })?;
                }
                cmd=queued.recv()=>{
                    let Some(cmd)=cmd else{break;};
                    tokio::select!{
                        biased;
                        ()=signal.cancelled()=>break,
                        write=tokio::time::timeout(limits.deadline,socket.send(cmd))=>write.map_err(|_|Error::Other("realtime write deadline exceeded".into()))??,
                    }
                }
            }
        }
        let _ = tokio::time::timeout(Duration::from_millis(200), socket.close()).await;
        Ok(())
    });
    Ok(Box::new(Owner {
        sender: Arc::new(Sender {
            wire,
            model: model.clone(),
            limits,
            commands,
            stop,
            detection: config.detection,
        }),
        negotiated: Some(negotiated),
        events: rx,
        worker: Some(worker),
    }))
}
async fn ack(
    socket: &mut NativeSocket,
    wire: &dyn codec::SocketProtocol,
    stage: codec::HandshakeStage,
    model: &ModelRef,
    scope: Option<&str>,
) -> Result<DetailedRealtimeFrame> {
    let msg = socket
        .receive()
        .await?
        .ok_or_else(|| Error::Codec("closed during realtime negotiation".into()))?;
    if !wire.acknowledged(&msg, stage) {
        return Err(Error::Codec(
            "provider did not acknowledge realtime session configuration".into(),
        ));
    }
    codec::decode(wire, &msg, model, scope)
}
struct Sender {
    wire: Arc<dyn codec::SocketProtocol>,
    model: ModelRef,
    limits: SessionLimits,
    commands: mpsc::Sender<String>,
    stop: Cancellation,
    detection: TurnDetection,
}
impl RealtimeSender for Sender {
    fn try_send(&self, command: RealtimeCommand) -> Result<()> {
        if self.stop.is_cancelled() {
            return Err(Error::Cancelled);
        }
        let permit = self.commands.try_reserve().map_err(|e| match e {
            mpsc::error::TrySendError::Full(()) => Error::LimitExceeded {
                what: "queued realtime commands".into(),
                limit: self.limits.depth,
            },
            mpsc::error::TrySendError::Closed(()) => Error::Cancelled,
        })?;
        let frame = self
            .wire
            .command(&self.model, self.detection, command, self.limits.bytes)?;
        permit.send(frame);
        Ok(())
    }
}
struct Owner {
    negotiated: Option<DetailedRealtimeFrame>,
    sender: Arc<Sender>,
    events: mpsc::Receiver<DetailedRealtimeFrame>,
    worker: Option<JoinHandle<Result<()>>>,
}
impl Owner {
    async fn next_frame(&mut self) -> Result<Option<DetailedRealtimeFrame>> {
        if let Some(frame) = self.negotiated.take() {
            return Ok(Some(frame));
        }
        if let Some(frame) = self.events.recv().await {
            return Ok(Some(frame));
        }
        if let Some(worker) = &mut self.worker {
            let result = worker.await;
            self.worker = None;
            result.map_err(|_| Error::Other("realtime worker stopped unexpectedly".into()))??;
        }
        Ok(None)
    }
}
#[async_trait::async_trait]
impl RealtimeSession for Owner {
    fn sender(&self) -> Arc<dyn RealtimeSender> {
        self.sender.clone()
    }
    async fn receive(&mut self) -> Result<Option<RealtimeFrame>> {
        Ok(self
            .next_frame()
            .await?
            .map(DetailedRealtimeFrame::into_frame))
    }
    async fn receive_detailed(&mut self) -> Result<Option<DetailedRealtimeFrame>> {
        self.next_frame().await
    }
    async fn shutdown(&mut self) {
        self.sender.stop.cancel();
        self.negotiated = None;
        self.events.close();
        if let Some(worker) = &mut self.worker {
            let _ = worker.await;
        }
        self.worker = None;
        while self.events.try_recv().is_ok() {}
    }
}
impl Drop for Owner {
    fn drop(&mut self) {
        self.sender.stop.cancel();
        if let Some(worker) = &self.worker {
            worker.abort();
        }
    }
}
