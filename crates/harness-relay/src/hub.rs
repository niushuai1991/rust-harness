//! 配对与房间状态机。token 即房间主键；房间闲置回收或中转重启丢失后，桌面带 token 重连即按原 token 重建。
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use harness_remote_protocol::{Frame, write_frame};
use rand::RngExt;
use std::sync::Arc;
use tokio::sync::mpsc;

use crate::dist::DistCache;

/// 连接的下行通道：向 peer 发送的帧由连接泵序列化写出；drop 即触发对端关闭。
pub type PeerTx = mpsc::Sender<String>;

#[derive(Debug, Clone)]
pub struct HubConfig {
    /// 配对码有效期。
    pub pair_ttl: Duration,
    /// 两端均离线后房间的回收时限；回收释放内存，桌面重连时按 token 重建，不影响配对关系。
    pub room_idle_ttl: Duration,
}

impl Default for HubConfig {
    fn default() -> Self {
        Self {
            pair_ttl: Duration::from_secs(5 * 60),
            room_idle_ttl: Duration::from_secs(10 * 60),
        }
    }
}

/// 连接泵交给 hub 的 peer 下行端。
#[derive(Debug)]
pub struct Peer {
    tx: PeerTx,
}

impl Peer {
    pub fn new(tx: PeerTx) -> Self {
        Self { tx }
    }
    pub async fn send_text(&self, text: String) -> bool {
        self.tx.send(text).await.is_ok()
    }
    /// 非阻塞投递：通道满或连接已关闭时丢弃（实时事件流语义，不背压）。
    pub fn try_send(&self, text: String) -> bool {
        self.tx.try_send(text).is_ok()
    }
}

/// 绑定结果。
#[derive(Debug, Clone, PartialEq)]
pub enum BindOutcome {
    /// 桌面无 token 首次接入：新房间 + 待扫码配对码。
    DeviceWaitingPair { pair_code: String, token: String },
    /// 桌面以 token 重连；`paired` 表示房间内当前是否有手机。
    DeviceBound { paired: bool, token: String },
    /// 手机扫码配对成功。
    PhoneBound { token: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BindError {
    PairInvalid,
    PairExpired,
    RoomGone,
    PhoneBusy,
}

impl BindError {
    pub fn message(self) -> &'static str {
        match self {
            Self::PairInvalid => "配对码不存在或已被使用",
            Self::PairExpired => "配对码已过期，请在桌面端重新生成",
            Self::RoomGone => "房间令牌无效或已被回收，请在桌面端重新配对",
            Self::PhoneBusy => "该电脑已有手机连接，请先断开原连接",
        }
    }
}

struct Room {
    device: Option<Peer>,
    phone: Option<Peer>,
    /// 双端均离线的起始时刻；任一端在线时为 None。
    idle_since: Option<Instant>,
    /// 桌面推送的前端产物缓存；随房间回收一起释放，重建后由桌面重新推送。
    dist: Option<Arc<DistCache>>,
}

struct PendingPair {
    token: String,
    created_at: Instant,
}

#[derive(Default)]
struct State {
    pairs: HashMap<String, PendingPair>,
    rooms: HashMap<String, Room>,
}

pub struct Hub {
    config: HubConfig,
    state: std::sync::Mutex<State>,
}

impl Hub {
    pub fn new(config: HubConfig) -> Self {
        Self {
            config,
            state: std::sync::Mutex::new(State::default()),
        }
    }

    fn random_hex(len: usize) -> String {
        let mut rng = rand::rng();
        (0..len)
            .map(|_| format!("{:x}", rng.random::<u8>() & 0xF))
            .collect()
    }

    fn random_pair_code(state: &State) -> String {
        loop {
            let code: String = (0..8)
                .map(|_| char::from(b'0' + rand::rng().random_range(0..10)))
                .collect();
            if !state.pairs.contains_key(&code) {
                return code;
            }
        }
    }

    /// 桌面接入：带 token 重连旧房间（房间不在时按原 token 重建，见模块注释），
    /// 否则创建房间并出配对码。
    pub fn bind_device(&self, peer: Peer, token: Option<String>) -> Result<BindOutcome, BindError> {
        let mut state = self.state.lock().expect("hub mutex poisoned");
        if let Some(token) = token.filter(|token| !token.is_empty()) {
            let room = state.rooms.entry(token.clone()).or_insert_with(|| Room {
                device: None,
                phone: None,
                idle_since: None,
                dist: None,
            });
            room.device = Some(peer);
            room.idle_since = None;
            return Ok(BindOutcome::DeviceBound {
                paired: room.phone.is_some(),
                token,
            });
        }
        // 无 token：新房间。
        let token = Self::random_hex(32);
        let pair_code = Self::random_pair_code(&state);
        state.pairs.insert(
            pair_code.clone(),
            PendingPair {
                token: token.clone(),
                created_at: Instant::now(),
            },
        );
        state.rooms.insert(
            token.clone(),
            Room {
                device: Some(peer),
                phone: None,
                idle_since: None,
                dist: None,
            },
        );
        Ok(BindOutcome::DeviceWaitingPair { pair_code, token })
    }

    /// 手机扫码接入：校验配对码并绑定到房间。
    pub fn bind_phone(&self, peer: Peer, pair: &str) -> Result<BindOutcome, BindError> {
        let mut state = self.state.lock().expect("hub mutex poisoned");
        let Some(pending) = state.pairs.get(pair) else {
            return Err(BindError::PairInvalid);
        };
        if pending.created_at.elapsed() > self.config.pair_ttl {
            state.pairs.remove(pair);
            return Err(BindError::PairExpired);
        }
        let token = pending.token.clone();
        // 先做只读校验并释放借用，再原子地消费配对码并绑定。
        let Some(room) = state.rooms.get(&token) else {
            state.pairs.remove(pair);
            return Err(BindError::RoomGone);
        };
        if room.phone.is_some() {
            return Err(BindError::PhoneBusy);
        }
        state.pairs.remove(pair);
        let room = state.rooms.get_mut(&token).expect("房间已在上方确认存在");
        room.phone = Some(peer);
        room.idle_since = None;
        Ok(BindOutcome::PhoneBound { token })
    }

    /// 手机以房间 token 重连（断网恢复、页面刷新）：绑定到原房间并替换旧连接。
    pub fn bind_phone_token(&self, peer: Peer, token: &str) -> Result<BindOutcome, BindError> {
        let mut state = self.state.lock().expect("hub mutex poisoned");
        let Some(room) = state.rooms.get_mut(token) else {
            return Err(BindError::RoomGone);
        };
        room.phone = Some(peer);
        room.idle_since = None;
        Ok(BindOutcome::PhoneBound {
            token: token.to_string(),
        })
    }

    /// 把任意链路帧投递给房间内指定端（PeerState 信号用）；投递失败静默忽略。
    pub fn send_frame_to(&self, token: &str, target_device: bool, frame: &Frame) {
        let state = self.state.lock().expect("hub mutex poisoned");
        let Some(room) = state.rooms.get(token) else {
            return;
        };
        let peer = if target_device {
            room.device.as_ref()
        } else {
            room.phone.as_ref()
        };
        if let (Some(peer), Ok(text)) = (peer, write_frame(frame)) {
            let _ = peer.try_send(text);
        }
    }

    /// 房间内透传：把一端的原始业务负载发给另一端；对端不在线时静默丢弃。
    pub fn forward(&self, token: &str, from_device: bool, payload: &serde_json::Value) -> bool {
        let state = self.state.lock().expect("hub mutex poisoned");
        let Some(room) = state.rooms.get(token) else {
            return false;
        };
        let peer = if from_device {
            room.phone.as_ref()
        } else {
            room.device.as_ref()
        };
        let frame = serde_json::json!({"type": "data", "payload": payload});
        match peer {
            Some(peer) => peer.try_send(frame.to_string()),
            None => false,
        }
    }

    /// 桌面推送前端产物归档：解包后存入房间缓存。
    ///
    /// 归档哈希与现缓存一致时跳过解压；房间不存在（尚未绑定）时拒绝。
    /// 解包失败返回错误文本，由中转以 `DistAck` 回给桌面。
    pub fn store_dist(
        &self,
        token: &str,
        version: &str,
        hash: &str,
        data: &str,
    ) -> Result<(), String> {
        let mut state = self.state.lock().expect("hub mutex poisoned");
        let Some(room) = state.rooms.get_mut(token) else {
            return Err("房间不存在，归档推送被拒绝".into());
        };
        if room.dist.as_ref().is_some_and(|cache| cache.hash == hash) {
            return Ok(());
        }
        let cache = crate::dist::unpack(version, hash, data)?;
        room.dist = Some(Arc::new(cache));
        Ok(())
    }

    /// 房间内缓存的归档哈希；无缓存或房间不存在返回 None。
    pub fn dist_hash(&self, token: &str) -> Option<String> {
        let state = self.state.lock().expect("hub mutex poisoned");
        state
            .rooms
            .get(token)
            .and_then(|room| room.dist.as_ref().map(|cache| cache.hash.clone()))
    }

    /// 房间内的前端产物缓存（手机页面托管用）。
    pub fn dist_cache(&self, token: &str) -> Option<Arc<DistCache>> {
        let state = self.state.lock().expect("hub mutex poisoned");
        state.rooms.get(token).and_then(|room| room.dist.clone())
    }

    /// 配对码对应的房间令牌（只读，不消费配对码）；过期或未知返回 None。
    pub fn token_for_pair(&self, pair: &str) -> Option<String> {
        let state = self.state.lock().expect("hub mutex poisoned");
        state.pairs.get(pair).map(|pending| pending.token.clone())
    }

    /// 连接关闭时摘除 peer；房间空闲计时从双端皆离线开始。
    pub fn detach(&self, token: &str, from_device: bool) {
        let mut state = self.state.lock().expect("hub mutex poisoned");
        if let Some(room) = state.rooms.get_mut(token) {
            if from_device {
                room.device = None;
            } else {
                room.phone = None;
            }
            if room.device.is_none() && room.phone.is_none() {
                room.idle_since = Some(Instant::now());
            }
        }
    }

    /// 回收过期配对码与闲置房间。
    pub fn sweep(&self) {
        let mut state = self.state.lock().expect("hub mutex poisoned");
        state
            .pairs
            .retain(|_, pending| pending.created_at.elapsed() <= self.config.pair_ttl);
        state.rooms.retain(|_, room| {
            room.idle_since
                .is_none_or(|since| since.elapsed() <= self.config.room_idle_ttl)
        });
    }

    /// 周期回收任务；随进程常驻。
    pub fn spawn_sweeper(self: &std::sync::Arc<Self>) -> tokio::task::JoinHandle<()> {
        let hub = self.clone();
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(Duration::from_secs(60));
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                ticker.tick().await;
                hub.sweep();
            }
        })
    }

    /// 测试观察：房间内两端在线状态。
    #[cfg(test)]
    pub fn room_snapshot(&self, token: &str) -> Option<(bool, bool)> {
        let state = self.state.lock().expect("hub mutex poisoned");
        state
            .rooms
            .get(token)
            .map(|room| (room.device.is_some(), room.phone.is_some()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn peer() -> (Peer, mpsc::Receiver<String>) {
        let (tx, rx) = mpsc::channel(64);
        (Peer::new(tx), rx)
    }

    #[test]
    fn device_without_token_creates_room_and_pair_code() {
        let hub = Hub::new(HubConfig::default());
        let (device, _rx) = peer();
        match hub.bind_device(device, None).expect("device binds") {
            BindOutcome::DeviceWaitingPair { pair_code, token } => {
                assert_eq!(pair_code.len(), 8);
                assert_eq!(hub.room_snapshot(&token), Some((true, false)));
                // 房间以 token 为主键存在
                assert!(hub.forward(&token, false, &serde_json::json!({"probe": 1})));
            }
            other => panic!("unexpected outcome {other:?}"),
        }
    }

    #[tokio::test]
    async fn device_rejoin_with_token_keeps_room() {
        let hub = Hub::new(HubConfig::default());
        let (device, _rx) = peer();
        let token = match hub.bind_device(device, None).expect("device binds") {
            BindOutcome::DeviceWaitingPair { token, .. } => token,
            other => panic!("unexpected outcome {other:?}"),
        };
        hub.detach(&token, true);
        let (device2, _rx2) = peer();
        match hub
            .bind_device(device2, Some(token.clone()))
            .expect("rejoin binds")
        {
            BindOutcome::DeviceBound { paired, token: t } => {
                assert!(!paired);
                assert_eq!(t, token);
            }
            other => panic!("unexpected outcome {other:?}"),
        }
    }

    #[test]
    fn unknown_token_rebuilds_room_in_place() {
        let hub = Hub::new(HubConfig::default());
        let (device, _rx) = peer();
        // 桌面持 token 但房间不在（闲置回收 / 中转重启）：按原 token 重建房间，
        // 桌面保持已配对态，手机旧 token 随之继续有效。
        match hub
            .bind_device(device, Some("stale".into()))
            .expect("带 token 的桌面应按需重建房间")
        {
            BindOutcome::DeviceBound { paired, token } => {
                assert!(!paired, "重建房间时尚无手机在线");
                assert_eq!(token, "stale");
            }
            other => panic!("unexpected outcome {other:?}"),
        }
        assert_eq!(hub.room_snapshot("stale"), Some((true, false)));
        // 重建后的房间可正常透传。
        let (phone, _prx) = peer();
        hub.bind_phone_token(phone, "stale")
            .expect("手机旧 token 应能重连重建后的房间");
        assert!(hub.forward("stale", true, &serde_json::json!({"probe": 1})));
    }

    #[test]
    fn phone_pairing_single_use() {
        let hub = Hub::new(HubConfig::default());
        let (device, _rx) = peer();
        let pair = match hub.bind_device(device, None).expect("device binds") {
            BindOutcome::DeviceWaitingPair { pair_code, .. } => pair_code,
            other => panic!("unexpected outcome {other:?}"),
        };
        let (phone, _prx) = peer();
        let token = match hub.bind_phone(phone, &pair).expect("phone binds") {
            BindOutcome::PhoneBound { token } => token,
            other => panic!("unexpected outcome {other:?}"),
        };
        assert_eq!(hub.room_snapshot(&token), Some((true, true)));
        // 配对码一次性：再次使用拒绝
        let (phone2, _prx2) = peer();
        assert_eq!(hub.bind_phone(phone2, &pair), Err(BindError::PairInvalid));
    }

    #[test]
    fn phone_token_rebind_replaces_slot() {
        let hub = Hub::new(HubConfig::default());
        let (device, _rx) = peer();
        let pair = match hub.bind_device(device, None).expect("device binds") {
            BindOutcome::DeviceWaitingPair { pair_code, .. } => pair_code,
            other => panic!("unexpected outcome {other:?}"),
        };
        let (phone, _prx) = peer();
        let token = match hub.bind_phone(phone, &pair).expect("phone binds") {
            BindOutcome::PhoneBound { token } => token,
            other => panic!("unexpected outcome {other:?}"),
        };
        hub.detach(&token, false);
        // 未知 token 拒绝；已知 token 重连替换槽位。
        let (phone2, _prx2) = peer();
        assert_eq!(
            hub.bind_phone_token(phone2, "nope"),
            Err(BindError::RoomGone)
        );
        let (phone3, _prx3) = peer();
        match hub.bind_phone_token(phone3, &token).expect("phone rebinds") {
            BindOutcome::PhoneBound { token: t } => assert_eq!(t, token),
            other => panic!("unexpected outcome {other:?}"),
        }
        assert_eq!(hub.room_snapshot(&token), Some((true, true)));
    }

    #[test]
    fn phone_pair_requires_known_code() {
        let hub = Hub::new(HubConfig::default());
        let (phone, _rx) = peer();
        assert_eq!(
            hub.bind_phone(phone, "00000000"),
            Err(BindError::PairInvalid)
        );
    }

    #[test]
    fn forward_reaches_other_peer_only() {
        let hub = Hub::new(HubConfig::default());
        let (device, mut drx) = peer();
        let pair = match hub.bind_device(device, None).expect("device binds") {
            BindOutcome::DeviceWaitingPair { pair_code, .. } => pair_code,
            other => panic!("unexpected outcome {other:?}"),
        };
        let (phone, mut prx) = peer();
        let token = match hub.bind_phone(phone, &pair).expect("phone binds") {
            BindOutcome::PhoneBound { token } => token,
            other => panic!("unexpected outcome {other:?}"),
        };
        assert!(hub.forward(&token, true, &serde_json::json!({"kind": "cmd"})));
        assert!(drx.try_recv().is_err(), "device 不应收到自己发的帧");
        let got = prx.try_recv().expect("phone receives");
        assert!(got.contains(r#""payload":{"kind":"cmd"}"#));
        // 手机回程
        assert!(hub.forward(&token, false, &serde_json::json!({"kind": "cmd-res"})));
        assert!(drx.try_recv().is_ok());
    }

    #[test]
    fn sweep_recycles_expired_pairs_and_idle_rooms() {
        let hub = Hub::new(HubConfig {
            pair_ttl: Duration::from_millis(20),
            room_idle_ttl: Duration::from_millis(20),
        });
        let (device, _rx) = peer();
        let pair = match hub.bind_device(device, None).expect("device binds") {
            BindOutcome::DeviceWaitingPair { pair_code, token } => (pair_code, token),
            other => panic!("unexpected outcome {other:?}"),
        };
        hub.detach(&pair.1, true);
        std::thread::sleep(Duration::from_millis(40));
        hub.sweep();
        let (phone, _prx) = peer();
        assert_eq!(hub.bind_phone(phone, &pair.0), Err(BindError::PairInvalid));
        // 房间回收后桌面带 token 重连按需重建，而不是拒绝。
        let (device2, _rx2) = peer();
        match hub
            .bind_device(device2, Some(pair.1.clone()))
            .expect("回收后重连应重建房间")
        {
            BindOutcome::DeviceBound { paired, token } => {
                assert!(!paired);
                assert_eq!(token, pair.1);
            }
            other => panic!("unexpected outcome {other:?}"),
        }
    }

    fn dist_data(name: &str, content: &[u8]) -> String {
        crate::dist::build_archive(
            &[
                ("index.html", "<html>ok</html>".as_bytes()),
                (name, content),
            ],
            &[],
        )
    }

    #[test]
    fn store_dist_caches_and_dedups_by_hash() {
        let hub = Hub::new(HubConfig::default());
        let (device, _rx) = peer();
        let token = match hub.bind_device(device, None).expect("device binds") {
            BindOutcome::DeviceWaitingPair { token, .. } => token,
            other => panic!("unexpected outcome {other:?}"),
        };
        assert_eq!(hub.dist_hash(&token), None, "新房间无缓存");
        let data = dist_data("assets/app.js", b"v1");
        hub.store_dist(&token, "0.5.0", "hash-1", &data)
            .expect("first push");
        assert_eq!(hub.dist_hash(&token).as_deref(), Some("hash-1"));
        let cache = hub.dist_cache(&token).expect("cache present");
        assert_eq!(cache.version, "0.5.0");
        assert_eq!(cache.files.get("assets/app.js").unwrap(), b"v1".as_slice());
        // 相同哈希的重复推送跳过解压：内容不同也不生效
        let fake =
            crate::dist::build_archive(&[("index.html", "<html>other</html>".as_bytes())], &[]);
        hub.store_dist(&token, "0.5.0", "hash-1", &fake)
            .expect("dedup push");
        let cache = hub.dist_cache(&token).expect("cache still present");
        assert_eq!(cache.files.get("assets/app.js").unwrap(), b"v1".as_slice());
        // 新哈希覆盖
        let data2 = dist_data("assets/app.js", b"v2");
        hub.store_dist(&token, "0.6.0", "hash-2", &data2)
            .expect("second push");
        let cache = hub.dist_cache(&token).expect("cache replaced");
        assert_eq!(cache.hash, "hash-2");
        assert_eq!(cache.files.get("assets/app.js").unwrap(), b"v2".as_slice());
    }

    #[test]
    fn store_dist_rejects_bad_archive_and_unknown_room() {
        let hub = Hub::new(HubConfig::default());
        assert!(hub.store_dist("ghost", "0.5.0", "h", "data").is_err());
        let (device, _rx) = peer();
        let token = match hub.bind_device(device, None).expect("device binds") {
            BindOutcome::DeviceWaitingPair { token, .. } => token,
            other => panic!("unexpected outcome {other:?}"),
        };
        let err = hub
            .store_dist(&token, "0.5.0", "bad", "!!!not-base64!!!")
            .expect_err("bad archive");
        assert!(err.contains("base64"), "{err}");
        assert_eq!(hub.dist_hash(&token), None, "失败推送不落缓存");
        // 缺 index.html 的归档同样拒绝
        let no_index = crate::dist::build_archive(&[("assets/x.js", b"x")], &[]);
        assert!(hub.store_dist(&token, "0.5.0", "h2", &no_index).is_err());
    }

    #[test]
    fn dist_cache_is_scoped_to_room() {
        let hub = Hub::new(HubConfig::default());
        let (device_a, _ax) = peer();
        let token_a = match hub.bind_device(device_a, None).expect("device a") {
            BindOutcome::DeviceWaitingPair { token, .. } => token,
            other => panic!("unexpected outcome {other:?}"),
        };
        let (device_b, _bx) = peer();
        let token_b = match hub.bind_device(device_b, None).expect("device b") {
            BindOutcome::DeviceWaitingPair { token, .. } => token,
            other => panic!("unexpected outcome {other:?}"),
        };
        hub.store_dist(&token_a, "0.5.0", "hash-a", &dist_data("assets/a.js", b"a"))
            .expect("push a");
        hub.store_dist(&token_b, "0.4.0", "hash-b", &dist_data("assets/b.js", b"b"))
            .expect("push b");
        assert_eq!(hub.dist_hash(&token_a).as_deref(), Some("hash-a"));
        assert_eq!(hub.dist_hash(&token_b).as_deref(), Some("hash-b"));
        assert!(
            hub.dist_cache(&token_a)
                .unwrap()
                .files
                .contains_key("assets/a.js")
        );
        assert!(
            !hub.dist_cache(&token_a)
                .unwrap()
                .files
                .contains_key("assets/b.js")
        );
    }

    #[test]
    fn sweep_drops_dist_cache_with_room() {
        let hub = Hub::new(HubConfig {
            pair_ttl: Duration::from_secs(5 * 60),
            room_idle_ttl: Duration::from_millis(20),
        });
        let (device, _rx) = peer();
        let token = match hub.bind_device(device, None).expect("device binds") {
            BindOutcome::DeviceWaitingPair { token, .. } => token,
            other => panic!("unexpected outcome {other:?}"),
        };
        hub.store_dist(&token, "0.5.0", "hash-1", &dist_data("assets/x.js", b"x"))
            .expect("push");
        hub.detach(&token, true);
        std::thread::sleep(Duration::from_millis(40));
        hub.sweep();
        assert_eq!(hub.dist_hash(&token), None, "房间回收后缓存随房间释放");
        // 桌面重连重建房间，缓存由桌面重新推送
        let (device2, _rx2) = peer();
        hub.bind_device(device2, Some(token.clone()))
            .expect("rebuild room");
        assert_eq!(hub.dist_hash(&token), None);
    }

    #[test]
    fn token_for_pair_is_read_only() {
        let hub = Hub::new(HubConfig::default());
        let (device, _rx) = peer();
        let pair = match hub.bind_device(device, None).expect("device binds") {
            BindOutcome::DeviceWaitingPair { pair_code, .. } => pair_code,
            other => panic!("unexpected outcome {other:?}"),
        };
        let token = hub
            .token_for_pair(&pair)
            .expect("pending pair resolves token");
        // 只读查询不消费配对码：手机随后仍可用同一码完成绑定
        let (phone, _prx) = peer();
        match hub.bind_phone(phone, &pair).expect("phone binds") {
            BindOutcome::PhoneBound { token: bound } => assert_eq!(bound, token),
            other => panic!("unexpected outcome {other:?}"),
        }
    }

    #[test]
    fn swept_room_rebuilds_and_phone_token_still_binds() {
        // 完整场景：配对 → 双端离线 → 房间被回收（等价于桌面长时间关闭或中转重启）
        // → 桌面带原 token 重连重建 → 手机旧 token 重连直接回到同一房间。
        let hub = Hub::new(HubConfig {
            pair_ttl: Duration::from_secs(5 * 60),
            room_idle_ttl: Duration::from_millis(20),
        });
        let (device, _rx) = peer();
        let pair = match hub.bind_device(device, None).expect("device binds") {
            BindOutcome::DeviceWaitingPair { pair_code, .. } => pair_code,
            other => panic!("unexpected outcome {other:?}"),
        };
        let (phone, _prx) = peer();
        let token = match hub.bind_phone(phone, &pair).expect("phone binds") {
            BindOutcome::PhoneBound { token } => token,
            other => panic!("unexpected outcome {other:?}"),
        };
        hub.detach(&token, true);
        hub.detach(&token, false);
        std::thread::sleep(Duration::from_millis(40));
        hub.sweep();
        assert_eq!(hub.room_snapshot(&token), None, "房间应已被回收");
        let (device2, _rx2) = peer();
        hub.bind_device(device2, Some(token.clone()))
            .expect("桌面重连应重建房间");
        let (phone2, _prx2) = peer();
        hub.bind_phone_token(phone2, &token)
            .expect("手机旧 token 应能重连");
        assert_eq!(hub.room_snapshot(&token), Some((true, true)));
    }
}
