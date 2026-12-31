//! Network client for server-hosted games (docs/multiplayer.md).
//!
//! `GameState::Online` is a parallel top-level flow: the local rules engine
//! (keyed to `GameState::Playing`) stays completely dormant; everything on
//! screen is driven by protocol messages. The server is authoritative — the
//! client renders state and picks from the moves it was offered.
//!
//! First pass: a functional text/button UI (lobby, phase, board summary,
//! moves, hand). The map view comes later.

use crate::GameState;
use adv_civ_protocol::*;
use base64::Engine;
use bevy::input::touch::TouchPhase;
use bevy::prelude::*;
use core::net::SocketAddr;
use core::time::Duration;
use lava_ui_builder::{LavaTheme, TextStyle, UIBuilder};
use lightyear::netcode::Key;
use lightyear::prelude::client::*;
use lightyear::prelude::*;
use std::sync::Mutex;
use std::sync::mpsc;

pub(crate) mod touch;
use touch::board_size;

const TICK_HZ: f64 = 32.0;

/// Where and who. Native reads env (JOIN_URL, SERVER_WS, SERVER_ADDR,
/// PLAYER_NAME); the browser reads the join link's query parameters
/// (`?name=…&api=…&ws=…`), defaulting to same-origin behind Caddy.
#[derive(Resource, Clone)]
pub struct NetworkSettings {
    /// Base URL of the HTTP join API (e.g. `http://127.0.0.1:5112`).
    /// `None` falls back to manual zero-key dev authentication.
    pub api_url: Option<String>,
    /// Explicit WebSocket URL override; otherwise the join response (token
    /// path) or `ws://server_addr` (dev path) decides.
    pub ws_override: Option<String>,
    /// Only used by the manual dev-auth path.
    pub server_addr: SocketAddr,
    pub player_name: String,
    /// The `civ_lobby` base URL that creates and finds games (see
    /// `online_setup`). Browser: the page's origin (or `?api=`); native:
    /// `LOBBY_URL`, default `http://127.0.0.1:8080`.
    pub lobby_url: Option<String>,
    /// The game being joined, once known (`?game=` / `GAME_CODE`, or the
    /// Create / Join screen). Keys the reconnect token.
    pub game_code: Option<String>,
    /// Link to send the other players, shown in the lobby panel.
    pub invite_link: Option<String>,
}

impl Default for NetworkSettings {
    #[cfg(not(target_family = "wasm"))]
    fn default() -> Self {
        let server_addr = std::env::var("SERVER_ADDR")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or_else(|| "127.0.0.1:5111".parse().expect("valid literal"));
        NetworkSettings {
            api_url: std::env::var("JOIN_URL").ok(),
            ws_override: std::env::var("SERVER_WS").ok(),
            server_addr,
            player_name: std::env::var("PLAYER_NAME").unwrap_or_else(|_| "Newcomer".into()),
            lobby_url: Some(
                std::env::var("LOBBY_URL").unwrap_or_else(|_| "http://127.0.0.1:8080".into()),
            ),
            game_code: std::env::var("GAME_CODE").ok(),
            invite_link: None,
        }
    }

    #[cfg(target_family = "wasm")]
    fn default() -> Self {
        let location = web_sys::window().expect("browser window").location();
        let search = location.search().unwrap_or_default();
        let params = web_sys::UrlSearchParams::new_with_str(&search).ok();
        let param = |key: &str| params.as_ref().and_then(|p| p.get(key));
        // The join API is same-origin by default (Caddy proxies /api/*, and
        // the single-binary server serves the client and the API on one
        // port). The WebSocket URL is *not* assumed same-origin: it comes
        // from the join response (the server's PUBLIC_WS) unless the link
        // overrides it with `?ws=`. That way one client build works both
        // behind Caddy (wss://domain/ws) and against a bare server on a LAN
        // (ws://host:5111), decided entirely by server config.
        let origin = location.origin().unwrap_or_default();
        let api = param("api").unwrap_or(origin);
        NetworkSettings {
            api_url: Some(api.clone()),
            ws_override: param("ws"),
            server_addr: "127.0.0.1:5111".parse().expect("valid literal"),
            player_name: param("name").unwrap_or_else(|| "Webfriend".into()),
            lobby_url: Some(api),
            game_code: param("game"),
            invite_link: None,
        }
    }
}

/// Successful answer from `POST /api/join`.
pub struct JoinInfo {
    pub token_b64: String,
    pub ws_url: String,
    /// Reconnect secret to save and send on the next join (see
    /// `docs/multiplayer.md`'s session-token section) — always present on a
    /// successful join, whether freshly minted or just the client's own
    /// token handed back.
    pub reconnect_token: Option<String>,
}

/// `localStorage` key for the reconnect secret (web client). Native builds
/// have no persistent storage story here and fall back to `RECONNECT_TOKEN`.
#[cfg(target_family = "wasm")]
const RECONNECT_TOKEN_KEY: &str = "adv_civ_reconnect_token";

/// One token per game: playing two games must not clobber the other's seat.
#[cfg(target_family = "wasm")]
fn reconnect_token_key(game_code: Option<&str>) -> String {
    match game_code {
        Some(code) => format!("{RECONNECT_TOKEN_KEY}:{code}"),
        None => RECONNECT_TOKEN_KEY.to_string(),
    }
}

#[cfg(target_family = "wasm")]
fn load_reconnect_token(game_code: Option<&str>) -> Option<String> {
    web_sys::window()?
        .local_storage()
        .ok()??
        .get_item(&reconnect_token_key(game_code))
        .ok()?
}

#[cfg(target_family = "wasm")]
fn save_reconnect_token(game_code: Option<&str>, token: &str) {
    if let Some(storage) = web_sys::window()
        .and_then(|w| w.local_storage().ok())
        .flatten()
    {
        let _ = storage.set_item(&reconnect_token_key(game_code), token);
    }
}

/// Native has no browser storage; a `RECONNECT_TOKEN` env var covers the
/// dev/manual-testing case symmetrically, but there's no way to persist a
/// freshly-minted one across runs beyond logging it for the developer to copy.
#[cfg(not(target_family = "wasm"))]
fn load_reconnect_token(_game_code: Option<&str>) -> Option<String> {
    std::env::var("RECONNECT_TOKEN").ok()
}

#[cfg(not(target_family = "wasm"))]
fn save_reconnect_token(_game_code: Option<&str>, token: &str) {
    info!("[NET] Reconnect token for next run: RECONNECT_TOKEN={token}");
}

/// In-flight token fetch; removed once resolved.
#[derive(Resource)]
struct JoinFetch(Mutex<mpsc::Receiver<Result<JoinInfo, String>>>);

/// Keep the current seat across transport failures even when browser storage
/// is unavailable. Removed on leaving this game.
#[derive(Resource)]
struct SessionToken(String);

/// True when this session authenticated with a ConnectToken — the seat was
/// already claimed via the HTTP join, so no JoinGame message is sent.
#[derive(Resource, Default)]
struct UsedTokenAuth(bool);

/// Everything the online UI renders, mirrored from server messages.
#[derive(Resource, Default)]
pub struct NetGame {
    pub connected: bool,
    pub seated_as: Option<(String, GameFaction)>,
    pub lobby: Option<LobbyState>,
    pub phase: Option<NetPhase>,
    pub moves: Vec<(usize, NetGameMove)>,
    move_page: usize,
    token_choice: Option<TokenChoice>,
    pub board: Option<GameStateView>,
    pub hand: Vec<(TradeCard, usize)>,
    pub last_error: Option<String>,
    /// First click of a two-area movement move; the second click on a valid
    /// target submits it. Cleared on submit, phase change, or new moves.
    pub selected_source: Option<AreaId>,
    /// Every currently-open trade offer, from anyone (rule 28.1's "open
    /// negotiation" is public); see `docs/multiplayer.md`.
    pub trade: TradeOffersView,
    /// UI rebuild flag — set by every mutation above.
    dirty: bool,
}

impl NetGame {
    fn touch(&mut self) {
        self.dirty = true;
    }
}

/// Written by move buttons, drained into the lightyear sender.
#[derive(Message)]
enum SubmitNetMove {
    Choose(usize),
    Confirm(TokenChoice),
}

/// Written by the "Propose Offer" button, drained into the lightyear sender.
#[derive(Message)]
pub struct SubmitProposeTradeOffer(pub ProposeTradeOffer);

/// Written by an offer's "Accept" button.
#[derive(Message)]
pub struct SubmitAcceptTradeOffer(pub NetOfferId);

/// Written by a "Settle" button.
#[derive(Message)]
pub struct SubmitSettleTradeOffer(pub SettleTradeOffer);

/// Written by the trade panel's "End round" button.
#[derive(Message)]
pub struct SubmitEndTradeRound(pub u32);

/// The full set of commodity (non-calamity) trade cards, in a fixed order —
/// there's no `TradeCard::ALL` in the protocol crate, and the propose-offer
/// UI cycles through this list rather than needing a full picker widget.
const COMMODITY_CARDS: [TradeCard; 18] = [
    TradeCard::Ochre,
    TradeCard::Hides,
    TradeCard::Iron,
    TradeCard::Papyrus,
    TradeCard::Salt,
    TradeCard::Timber,
    TradeCard::Grain,
    TradeCard::Oil,
    TradeCard::Cloth,
    TradeCard::Wine,
    TradeCard::Bronze,
    TradeCard::Silver,
    TradeCard::Spices,
    TradeCard::Resin,
    TradeCard::Gems,
    TradeCard::Dye,
    TradeCard::Gold,
    TradeCard::Ivory,
];

mod trade;
use trade::TradeDraft;

/// The lightyear client connection entity for this session.
#[derive(Resource)]
struct NetClient(Entity);

#[derive(Component, Default)]
struct OnlineUiRoot;

pub struct NetworkClientPlugin;

impl Plugin for NetworkClientPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(ClientPlugins {
            tick_duration: Duration::from_secs_f64(1.0 / TICK_HZ),
        });
        app.add_plugins(ProtocolPlugin);
        app.init_resource::<NetGame>()
            .insert_resource(NetworkSettings::default())
            .add_message::<SubmitNetMove>()
            .add_message::<SubmitProposeTradeOffer>()
            .add_message::<SubmitAcceptTradeOffer>()
            .add_message::<SubmitEndTradeRound>()
            .add_message::<SubmitSettleTradeOffer>()
            .init_resource::<UsedTokenAuth>()
            .init_resource::<NetMapState>()
            .init_resource::<TradeDraft>()
            .add_systems(
                First,
                touch::scroll
                    .in_set(bevy::picking::PickingSystems::PostInput)
                    .run_if(|state: Res<State<GameState>>| {
                        matches!(
                            state.get(),
                            GameState::Online | GameState::OnlineSetup | GameState::Menu
                        )
                    }),
            )
            .add_systems(
                PostUpdate,
                touch::layout.before(bevy::ui::UiSystems::Prepare),
            )
            .add_systems(OnEnter(GameState::Online), start_join)
            .add_systems(Update, auto_online.run_if(in_state(GameState::Menu)))
            .add_systems(OnExit(GameState::Online), disconnect_and_cleanup)
            .add_systems(
                Update,
                (
                    poll_join_fetch.run_if(resource_exists::<JoinFetch>),
                    join_when_connected,
                    receive_net_messages,
                    detect_disconnect,
                    forward_submitted_moves,
                    forward_trade_actions,
                    spawn_net_map,
                    frame_online_map,
                    handle_map_click,
                    update_net_map_labels,
                    refresh_map_highlights,
                    rebuild_online_ui,
                )
                    .chain()
                    .run_if(in_state(GameState::Online)),
            );
    }
}

/// Dev convenience: AUTO_ONLINE=1 skips the menu straight into Online.
fn auto_online(mut next_state: ResMut<NextState<GameState>>) {
    if std::env::var("AUTO_ONLINE").is_ok_and(|v| !matches!(v.trim(), "" | "0")) {
        next_state.set(GameState::Online);
    }
}

fn start_join(
    mut commands: Commands,
    settings: Res<NetworkSettings>,
    mut net: ResMut<NetGame>,
    token: Option<Res<SessionToken>>,
    mut draft: ResMut<TradeDraft>,
) {
    *draft = TradeDraft::default();
    *net = NetGame::default();
    net.touch();

    if let Some(api_url) = settings.api_url.clone() {
        // Join-link flow: fetch a ConnectToken from the HTTP API, connect
        // once it arrives (poll_join_fetch).
        let (tx, rx) = mpsc::channel();
        commands.insert_resource(JoinFetch(Mutex::new(rx)));
        commands.insert_resource(UsedTokenAuth(true));
        info!("Requesting join token from {api_url} …");
        request_join_token(
            api_url,
            settings.player_name.clone(),
            token
                .map(|t| t.0.clone())
                .or_else(|| load_reconnect_token(settings.game_code.as_deref())),
            tx,
        );
    } else {
        // Dev fallback: zero-key manual auth straight at the socket.
        commands.insert_resource(UsedTokenAuth(false));
        let client_id = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(42, |d| d.as_nanos() as u64);
        let auth = Authentication::Manual {
            server_addr: settings.server_addr,
            client_id,
            private_key: Key::default(),
            protocol_id: PROTOCOL_ID,
        };
        let ws_url = settings
            .ws_override
            .clone()
            .unwrap_or_else(|| format!("ws://{}", settings.server_addr));
        spawn_connection(&mut commands, auth, ws_url, &mut net);
    }
}

/// POST /api/join off the main thread; the result comes back via mpsc.
#[cfg(not(target_family = "wasm"))]
fn request_join_token(
    api_url: String,
    name: String,
    reconnect_token: Option<String>,
    tx: mpsc::Sender<Result<JoinInfo, String>>,
) {
    std::thread::spawn(move || {
        let result = (|| {
            let response = ureq::post(&format!("{api_url}/api/join"))
                .send_string(
                    &serde_json::json!({ "name": name, "token": reconnect_token }).to_string(),
                )
                .map_err(|e| format!("join request failed: {e}"))?;
            let body = response
                .into_string()
                .map_err(|e| format!("join response unreadable: {e}"))?;
            parse_join_response(&body)
        })();
        let _ = tx.send(result);
    });
}

#[cfg(target_family = "wasm")]
fn request_join_token(
    api_url: String,
    name: String,
    reconnect_token: Option<String>,
    tx: mpsc::Sender<Result<JoinInfo, String>>,
) {
    wasm_bindgen_futures::spawn_local(async move {
        let result = async {
            let response = gloo_net::http::Request::post(&format!("{api_url}/api/join"))
                .body(serde_json::json!({ "name": name, "token": reconnect_token }).to_string())
                .map_err(|e| format!("join request invalid: {e}"))?
                .send()
                .await
                .map_err(|e| format!("join request failed: {e}"))?;
            let body = response
                .text()
                .await
                .map_err(|e| format!("join response unreadable: {e}"))?;
            parse_join_response(&body)
        }
        .await;
        let _ = tx.send(result);
    });
}

fn parse_join_response(body: &str) -> Result<JoinInfo, String> {
    let value: serde_json::Value =
        serde_json::from_str(body).map_err(|e| format!("join response not JSON: {e}"))?;
    if let Some(error) = value["error"].as_str() {
        return Err(format!("server refused: {error}"));
    }
    Ok(JoinInfo {
        token_b64: value["connect_token"]
            .as_str()
            .ok_or("join response missing connect_token")?
            .to_string(),
        ws_url: value["ws_url"]
            .as_str()
            .ok_or("join response missing ws_url")?
            .to_string(),
        reconnect_token: value["reconnect_token"].as_str().map(str::to_string),
    })
}

fn poll_join_fetch(
    mut commands: Commands,
    fetch: Res<JoinFetch>,
    settings: Res<NetworkSettings>,
    mut net: ResMut<NetGame>,
) {
    let result = match fetch.0.lock() {
        Ok(receiver) => match receiver.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => Err("join request abandoned".into()),
        },
        Err(_) => Err("join fetch poisoned".into()),
    };
    commands.remove_resource::<JoinFetch>();

    match result {
        Ok(info) => {
            // Keep the local copy current whether it's brand new or just the
            // one we already had handed back — see docs/multiplayer.md.
            if let Some(token) = &info.reconnect_token {
                save_reconnect_token(settings.game_code.as_deref(), token);
                commands.insert_resource(SessionToken(token.clone()));
            }
            let token_bytes = match base64::engine::general_purpose::STANDARD
                .decode(&info.token_b64)
                .map_err(|e| format!("token not base64: {e}"))
            {
                Ok(bytes) => bytes,
                Err(e) => {
                    net.last_error = Some(e);
                    net.touch();
                    return;
                }
            };
            let token = match lightyear::netcode::ConnectToken::try_from_bytes(&token_bytes) {
                Ok(token) => token,
                Err(e) => {
                    net.last_error = Some(format!("invalid ConnectToken: {e}"));
                    net.touch();
                    return;
                }
            };
            // An explicit override (?ws= / SERVER_WS) wins over the
            // server-advertised URL.
            let ws_url = settings.ws_override.clone().unwrap_or(info.ws_url);
            spawn_connection(
                &mut commands,
                Authentication::Token(token),
                ws_url,
                &mut net,
            );
        }
        Err(e) => {
            net.last_error = Some(e);
            net.touch();
        }
    }
}

fn spawn_connection(
    commands: &mut Commands,
    auth: Authentication,
    ws_url: String,
    net: &mut NetGame,
) {
    let Ok(netcode) = NetcodeClient::new(auth, NetcodeConfig::default()) else {
        net.last_error = Some("failed to build netcode client".into());
        net.touch();
        return;
    };
    // Native picks plain-vs-TLS itself; in the browser the ws/wss scheme of
    // the URL decides, and the config type is a unit struct.
    #[cfg(not(target_family = "wasm"))]
    let config = ClientConfig::builder().with_no_encryption();
    #[cfg(target_family = "wasm")]
    let config = ClientConfig;
    let client = commands
        .spawn((
            Client,
            Link::default().with_conditioner(None),
            netcode,
            WebSocketClientIo::from_url(config, ws_url.clone()),
            Name::new("Online game connection"),
        ))
        .id();
    commands.trigger(Connect { entity: client });
    commands.insert_resource(NetClient(client));
    info!("Connecting to {ws_url} …");
}

fn disconnect_and_cleanup(
    mut commands: Commands,
    client: Option<Res<NetClient>>,
    roots: Query<Entity, With<OnlineUiRoot>>,
    map_entities: Query<Entity, Or<(With<NetMapEntity>, With<NetMoveHighlight>)>>,
    mut map_state: ResMut<NetMapState>,
) {
    if let Some(client) = client {
        commands.entity(client.0).try_despawn();
        commands.remove_resource::<NetClient>();
    }
    commands.remove_resource::<JoinFetch>();
    commands.remove_resource::<SessionToken>();
    for root in roots.iter() {
        commands.entity(root).despawn();
    }
    for entity in map_entities.iter() {
        commands.entity(entity).despawn();
    }
    map_state.spawned = false;
    map_state.area_positions.clear();
}

// ───────────────────────────── Map view ─────────────────────────────
//
// The client ships the same map assets as the local game; the board image
// and per-area labels are world-space entities, with the protocol's
// GameStateView projected onto them. View-only: no game logic runs here.

#[derive(Component)]
struct NetMapEntity;

#[derive(Component)]
struct NetMapLabel(AreaId);

/// Marker dot drawn on a currently-clickable area.
#[derive(Component)]
struct NetMoveHighlight;

#[derive(Resource, Default)]
struct NetMapState {
    spawned: bool,
    /// World-space centre of each area, for click hit-testing.
    area_positions: bevy::platform::collections::HashMap<AreaId, Vec2>,
}

/// How close (world units) a click must land to count as hitting an area.
const CLICK_RADIUS: f32 = 35.0;
/// Width of the right-side UI panel; clicks there are not map clicks.
const PANEL_WIDTH: f32 = 460.0;

const MAP_CENTER: Vec3 = Vec3::new(1250.0, 662.5, 0.0);
const MAP_SIZE: Vec2 = Vec2::new(2500.0, 1325.0);

fn spawn_net_map(
    mut commands: Commands,
    maps: Res<Assets<crate::civilization::Map>>,
    textures: Res<crate::loading::TextureAssets>,
    mut state: ResMut<NetMapState>,
) {
    if state.spawned {
        return;
    }
    // The map RON loads within the first frames; poll until it's there.
    let Some((_, map)) = maps.iter().next() else {
        return;
    };

    commands.spawn((
        NetMapEntity,
        Sprite {
            image: textures.map.clone(),
            ..default()
        },
        Transform::from_xyz(MAP_CENTER.x, MAP_CENTER.y, -1.0),
    ));

    for area in &map.areas {
        state
            .area_positions
            .insert(AreaId(area.id), Vec2::new(area.x, area.y));
        commands.spawn((
            NetMapEntity,
            NetMapLabel(AreaId(area.id)),
            Text2d::new(String::new()),
            TextFont {
                font_size: FontSize::Px(18.0),
                ..default()
            },
            TextColor(Color::WHITE),
            Transform::from_xyz(area.x, area.y, 5.0),
        ));
    }

    state.spawned = true;
    info!("Online map view ready ({} areas)", map.areas.len());
}

fn map_frame(size: Vec2) -> (Vec3, f32) {
    let board = board_size(size);
    let scale = (MAP_SIZE.x / board.x.max(1.)).max(MAP_SIZE.y / board.y.max(1.)) * 1.05;
    (
        MAP_CENTER + ((size - board) * Vec2::new(0.5, -0.5) * scale).extend(0.),
        scale,
    )
}

pub(crate) fn frame_online_map(
    mut camera: Query<(&mut Transform, &mut Projection), With<crate::civilization::GameCamera>>,
    windows: Query<&Window>,
    touches: Res<Touches>,
    state: Res<State<GameState>>,
    mut last_size: Local<Vec2>,
    mut pair: Local<Option<([u64; 2], [Vec2; 2])>>,
) {
    let Ok(window) = windows.single() else { return };
    let Ok((mut transform, mut projection)) = camera.single_mut() else {
        return;
    };
    let size = window.size();
    if size != *last_size || state.is_changed() {
        *last_size = size;
        *pair = None;
        let (center, scale) = map_frame(size);
        transform.translation = center;
        if let Projection::Orthographic(ortho) = &mut *projection {
            ortho.scale = scale;
        }
    }
    let mut fingers = touches.iter();
    let (Some(a), Some(b), None) = (fingers.next(), fingers.next(), fingers.next()) else {
        *pair = None;
        return;
    };
    let (a, b) = if a.id() < b.id() { (a, b) } else { (b, a) };
    if ![a, b]
        .iter()
        .all(|t| t.start_position().cmplt(board_size(size)).all())
    {
        *pair = None;
        return;
    }
    let ids = [a.id(), b.id()];
    let points = [a.position(), b.position()];
    if let Some((prev, old)) = pair.replace((ids, points))
        && prev == ids
        && old != points
        && let Projection::Orthographic(ortho) = &mut *projection
    {
        touch::gesture(
            &mut transform.translation,
            &mut ortho.scale,
            size,
            old,
            points,
        );
    }
}

fn update_net_map_labels(net: Res<NetGame>, mut labels: Query<(&NetMapLabel, &mut Text2d)>) {
    if !net.is_changed() {
        return;
    }
    let Some(board) = &net.board else { return };
    let by_id: bevy::platform::collections::HashMap<AreaId, &AreaView> =
        board.areas.iter().map(|view| (view.area, view)).collect();
    for (label, mut text) in &mut labels {
        let Some(view) = by_id.get(&label.0) else {
            continue;
        };
        let mut parts: Vec<String> = Vec::new();
        if let Some(city) = view.city {
            parts.push(format!("[{}]", faction_short(city)));
        }
        parts.extend(
            view.population
                .iter()
                .map(|(faction, count)| format!("{}{count}", faction_short(*faction))),
        );
        text.0 = parts.join(" ");
    }
}

fn faction_short(faction: GameFaction) -> &'static str {
    match faction {
        GameFaction::Egypt => "Eg",
        GameFaction::Crete => "Cr",
        GameFaction::Africa => "Af",
        GameFaction::Asia => "As",
        GameFaction::Assyria => "Ay",
        GameFaction::Babylon => "Ba",
        GameFaction::Illyria => "Il",
        GameFaction::Iberia => "Ib",
        GameFaction::Thrace => "Th",
    }
}

/// The single area a move acts on directly (click it to submit), if any.
fn single_target_area(m: &NetGameMove) -> Option<AreaId> {
    match m {
        NetGameMove::PopulationExpansion { area, .. }
        | NetGameMove::BuildCity { area }
        | NetGameMove::EliminateCity { area, .. } => Some(*area),
        _ => None,
    }
}

/// (source, target) for two-area movement-type moves.
fn move_endpoints(m: &NetGameMove) -> Option<(AreaId, AreaId)> {
    match m {
        NetGameMove::Movement { source, target, .. }
        | NetGameMove::ShipFerry { source, target, .. }
        | NetGameMove::AttackArea { source, target, .. }
        | NetGameMove::AttackCity { source, target, .. } => Some((*source, *target)),
        _ => None,
    }
}

/// What a map click resolves to, given the current moves and selection.
#[derive(Debug, PartialEq, Eq)]
enum ClickOutcome {
    /// Submit this move index.
    Submit(usize),
    /// Update the in-progress movement source (Some) or clear it (None).
    SetSource(Option<AreaId>),
    /// Nothing actionable — leave state untouched.
    Nothing,
}

/// Pure decision for a map click. `clicked == None` means the click missed
/// every area (e.g. empty sea). Kept free of Bevy/IO so it can be unit
/// tested; [`handle_map_click`] does the hit-testing and applies the result.
fn resolve_map_click(
    moves: &[(usize, NetGameMove)],
    selected_source: Option<AreaId>,
    clicked: Option<AreaId>,
) -> ClickOutcome {
    let Some(clicked) = clicked else {
        // A miss only matters if it cancels an in-progress selection.
        return match selected_source {
            Some(_) => ClickOutcome::SetSource(None),
            None => ClickOutcome::Nothing,
        };
    };

    // A single-area move on the clicked area submits immediately.
    if let Some((idx, _)) = moves
        .iter()
        .find(|(_, m)| single_target_area(m) == Some(clicked))
    {
        return ClickOutcome::Submit(*idx);
    }

    // A valid target from the chosen source submits.
    if let Some(src) = selected_source
        && let Some((idx, _)) = moves
            .iter()
            .find(|(_, m)| move_endpoints(m) == Some((src, clicked)))
    {
        return ClickOutcome::Submit(*idx);
    }

    // Otherwise (re)pick a source if the clicked area is one, else clear.
    let clicked_is_source = moves
        .iter()
        .any(|(_, m)| move_endpoints(m).map(|(s, _)| s) == Some(clicked));
    let new_source = clicked_is_source.then_some(clicked);
    if new_source == selected_source {
        ClickOutcome::Nothing
    } else {
        ClickOutcome::SetSource(new_source)
    }
}

const MOVES_PER_PAGE: usize = 6;

/// Only commit on release. Once a drag or a second finger is seen, the
/// whole gesture is ineligible, even if it ends back at the starting point.
#[derive(Default)]
struct MapTap {
    fingers: Vec<u64>,
    origin: Option<Vec2>,
}

impl MapTap {
    fn update(&mut self, touch: &TouchInput, board: Vec2) -> Option<Vec2> {
        let pos = touch.position;
        match touch.phase {
            TouchPhase::Started => {
                self.origin = (self.fingers.is_empty() && pos.cmplt(board).all()).then_some(pos);
                self.fingers.push(touch.id);
            }
            TouchPhase::Moved | TouchPhase::Ended | TouchPhase::Canceled => {
                if !self.fingers.contains(&touch.id) {
                    return None;
                }
                if !pos.cmplt(board).all() || self.origin.is_some_and(|p| p.distance(pos) > 12.0) {
                    self.origin = None;
                }
                if touch.phase != TouchPhase::Moved {
                    self.fingers.retain(|id| *id != touch.id);
                    if touch.phase == TouchPhase::Ended {
                        return self.origin.take().map(|_| pos);
                    }
                    self.origin = None;
                }
            }
        }
        None
    }
}

/// Mouse clicks and single-finger taps share the same logical coordinates.
fn handle_map_click(
    mouse: Res<ButtonInput<MouseButton>>,
    mut touches: MessageReader<TouchInput>,
    mut tap: Local<MapTap>,
    windows: Query<&Window>,
    camera_q: Query<(&Camera, &GlobalTransform), With<crate::civilization::GameCamera>>,
    map_state: Res<NetMapState>,
    mut net: ResMut<NetGame>,
    mut submit: MessageWriter<SubmitNetMove>,
) {
    let Ok(window) = windows.single() else { return };
    let board = board_size(window.size());
    let touching = !touches.is_empty() || !tap.fingers.is_empty();
    let mut cursor = None;
    for touch in touches.read() {
        let point = tap.update(touch, board);
        if net.moves.is_empty() {
            tap.origin = None;
        }
        cursor = cursor.or(point);
    }
    if !touching && mouse.just_pressed(MouseButton::Left) {
        cursor = window.cursor_position();
    }
    let Some(cursor) = cursor else { return };
    if net.token_choice.is_some() || net.moves.is_empty() || !cursor.cmplt(board).all() {
        return;
    }
    let Ok((camera, cam_tf)) = camera_q.single() else {
        return;
    };
    let Ok(world) = camera.viewport_to_world_2d(cam_tf, cursor) else {
        return;
    };

    // Nearest area within the click radius (None = clicked empty sea).
    let mut clicked: Option<AreaId> = None;
    let mut best = CLICK_RADIUS;
    for (id, pos) in &map_state.area_positions {
        let d = world.distance(*pos);
        if d <= best {
            best = d;
            clicked = Some(*id);
        }
    }

    match resolve_map_click(&net.moves, net.selected_source, clicked) {
        ClickOutcome::Submit(idx) => {
            submit.write(SubmitNetMove::Choose(idx));
            net.selected_source = None;
        }
        ClickOutcome::SetSource(source) => {
            net.selected_source = source;
            net.touch();
        }
        ClickOutcome::Nothing => {}
    }
}

/// Spawn dot markers on clickable areas: green = submittable now, yellow =
/// the selected movement source. Rebuilt whenever the net state changes.
fn refresh_map_highlights(
    mut commands: Commands,
    net: Res<NetGame>,
    map_state: Res<NetMapState>,
    textures: Res<crate::loading::TextureAssets>,
    existing: Query<Entity, With<NetMoveHighlight>>,
) {
    if !net.is_changed() {
        return;
    }
    for entity in existing.iter() {
        commands.entity(entity).despawn();
    }
    if net.moves.is_empty() {
        return;
    }

    let green = Color::srgba(0.2, 1.0, 0.35, 0.55);
    let yellow = Color::srgba(1.0, 0.9, 0.2, 0.75);
    let spawn = |commands: &mut Commands, id: AreaId, color: Color| {
        if let Some(pos) = map_state.area_positions.get(&id) {
            commands.spawn((
                NetMoveHighlight,
                Sprite {
                    image: textures.dot.clone(),
                    color,
                    custom_size: Some(Vec2::splat(34.0)),
                    ..default()
                },
                Transform::from_xyz(pos.x, pos.y, 4.0),
            ));
        }
    };

    // Single-area moves: highlight every actionable area.
    let single: Vec<AreaId> = net
        .moves
        .iter()
        .filter_map(|(_, m)| single_target_area(m))
        .collect();
    if !single.is_empty() {
        for area in &single {
            spawn(&mut commands, *area, green);
        }
        debug!("Map highlights: {} single-area targets", single.len());
        return;
    }

    // Movement: sources to pick from, or — once a source is chosen — its
    // reachable targets.
    if let Some(src) = net.selected_source {
        spawn(&mut commands, src, yellow);
        for (_, m) in &net.moves {
            if let Some((s, t)) = move_endpoints(m)
                && s == src
            {
                spawn(&mut commands, t, green);
            }
        }
    } else {
        let mut seen = std::collections::HashSet::new();
        for (_, m) in &net.moves {
            if let Some((s, _)) = move_endpoints(m)
                && seen.insert(s)
            {
                spawn(&mut commands, s, green);
            }
        }
    }
}

fn detect_disconnect(
    client: Option<Res<NetClient>>,
    connected: Query<(), With<Connected>>,
    mut net: ResMut<NetGame>,
) {
    if net.connected && client.is_some_and(|c| !connected.contains(c.0)) {
        *net = NetGame {
            last_error: Some("Connection lost. Reconnect to reclaim your seat.".into()),
            ..default()
        };
        net.touch();
    }
}

fn join_when_connected(
    connected: Query<&mut MessageSender<JoinGame>, Added<Connected>>,
    settings: Res<NetworkSettings>,
    token_auth: Res<UsedTokenAuth>,
    mut net: ResMut<NetGame>,
) {
    for mut sender in connected {
        net.connected = true;
        net.touch();
        // Token sessions were seated by the HTTP join (the server matched
        // our netcode client id) — sending JoinGame too would race it.
        if token_auth.0 {
            info!("Connected — seat was claimed via the join API");
            continue;
        }
        info!("Connected — joining as {}", settings.player_name);
        sender.send::<ControlChannel>(JoinGame {
            player_name: settings.player_name.clone(),
            // Manual auth (this path only) has no HTTP round trip to carry
            // one; the server accepts a plain name match here, same as
            // before this change.
            reconnect_token: None,
        });
    }
}

#[allow(clippy::type_complexity)]
fn receive_net_messages(
    mut accepted: Query<&mut MessageReceiver<JoinAccepted>>,
    mut lobby: Query<&mut MessageReceiver<LobbyState>>,
    mut phases: Query<&mut MessageReceiver<PhaseChanged>>,
    mut moves: Query<&mut MessageReceiver<YourMoves>>,
    mut rejected: Query<&mut MessageReceiver<MoveRejected>>,
    mut board: Query<&mut MessageReceiver<GameStateView>>,
    mut hands: Query<&mut MessageReceiver<YourHand>>,
    mut trade_offers: Query<&mut MessageReceiver<TradeOffersView>>,
    mut draft: ResMut<TradeDraft>,
    mut net: ResMut<NetGame>,
) {
    for mut receiver in &mut accepted {
        for msg in receiver.receive() {
            net.seated_as = Some((msg.player_name, msg.faction));
            net.touch();
        }
    }
    for mut receiver in &mut lobby {
        for msg in receiver.receive() {
            net.lobby = Some(msg);
            net.touch();
        }
    }
    for mut receiver in &mut phases {
        for msg in receiver.receive() {
            net.token_choice = None;
            net.phase = Some(msg.phase);
            // Stale moves (and any in-progress selection) don't survive a
            // phase change.
            net.moves.clear();
            net.selected_source = None;
            net.touch();
        }
    }
    for mut receiver in &mut moves {
        for msg in receiver.receive() {
            net.token_choice = None;
            net.move_page = 0;
            net.moves = msg.moves;
            net.selected_source = None;
            net.touch();
        }
    }
    for mut receiver in &mut rejected {
        for msg in receiver.receive() {
            net.last_error = Some(format!("move {} rejected: {}", msg.move_index, msg.reason));
            net.touch();
        }
    }
    for mut receiver in &mut board {
        for msg in receiver.receive() {
            net.board = Some(msg);
            net.touch();
        }
    }
    for mut receiver in &mut hands {
        for msg in receiver.receive() {
            net.hand = msg.cards;
            net.touch();
        }
    }
    for mut receiver in &mut trade_offers {
        for msg in receiver.receive() {
            if net.trade.round != msg.round {
                *draft = TradeDraft::default();
            }
            net.trade = msg;
            net.touch();
        }
    }
}

/// Drains the three trade-action message types into the lightyear sender,
/// same shape as `forward_submitted_moves`.
fn forward_trade_actions(
    mut propose: MessageReader<SubmitProposeTradeOffer>,
    mut accept: MessageReader<SubmitAcceptTradeOffer>,
    mut settle: MessageReader<SubmitSettleTradeOffer>,
    mut end_round: MessageReader<SubmitEndTradeRound>,
    mut propose_senders: Query<&mut MessageSender<ProposeTradeOffer>>,
    mut accept_senders: Query<&mut MessageSender<AcceptTradeOffer>>,
    mut settle_senders: Query<&mut MessageSender<SettleTradeOffer>>,
    mut end_round_senders: Query<&mut MessageSender<EndTradeRound>>,
    mut net: ResMut<NetGame>,
) {
    for &SubmitEndTradeRound(round) in end_round.read() {
        for mut sender in &mut end_round_senders {
            sender.send::<ControlChannel>(EndTradeRound { round });
        }
        net.touch();
    }
    for SubmitProposeTradeOffer(offer) in propose.read() {
        for mut sender in &mut propose_senders {
            sender.send::<ControlChannel>(offer.clone());
        }
        net.touch();
    }
    for SubmitAcceptTradeOffer(offer) in accept.read() {
        for mut sender in &mut accept_senders {
            sender.send::<ControlChannel>(AcceptTradeOffer { offer: *offer });
        }
        net.touch();
    }
    for SubmitSettleTradeOffer(msg) in settle.read() {
        for mut sender in &mut settle_senders {
            sender.send::<ControlChannel>(msg.clone());
        }
        net.touch();
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct TokenChoice {
    index: usize,
    count: usize,
    max: usize,
}

impl TokenChoice {
    fn new(index: usize, action: &NetGameMove) -> Option<Self> {
        use NetGameMove::*;
        let max = match action {
            Movement { max_tokens, .. }
            | AttackArea { max_tokens, .. }
            | AttackCity { max_tokens, .. }
            | ShipFerry { max_tokens, .. }
            | PopulationExpansion { max_tokens, .. } => *max_tokens,
            _ => return None,
        };
        // Start with the same count the server would use for a quick move.
        (max > 1).then(|| Self {
            index,
            max,
            count: if matches!(action, PopulationExpansion { .. }) {
                max
            } else {
                max - 1
            },
        })
    }

    fn adjust(&mut self, delta: isize) {
        self.count = self.count.saturating_add_signed(delta).clamp(1, self.max);
    }
}

fn token_controls(ui: &mut UIBuilder, net: &NetGame, choice: TokenChoice) {
    let Some((_, action)) = net.moves.iter().find(|(i, _)| *i == choice.index) else {
        return;
    };
    ui.add_text_child(describe_net_move(action), Some(TextStyle::size(18.0)));
    for (label, delta) in [("One more token", 1), ("One fewer token", -1)] {
        ui.add_button_observe(
            label,
            |b| {
                b.size(percent(100.), px(56.0)).font_size(18.0);
            },
            move |_: On<bevy::ui_widgets::Activate>, mut net: ResMut<NetGame>| {
                if let Some(pick) = &mut net.token_choice {
                    pick.adjust(delta);
                    net.touch();
                }
            },
        );
    }
    ui.add_button_observe(
        format!("Confirm {} of {} tokens", choice.count, choice.max),
        |b| {
            b.size(percent(100.), px(56.0)).font_size(18.0);
        },
        move |_: On<bevy::ui_widgets::Activate>, mut out: MessageWriter<SubmitNetMove>| {
            out.write(SubmitNetMove::Confirm(choice));
        },
    );
    ui.add_button_observe(
        "Cancel",
        |b| {
            b.size(percent(100.), px(56.0)).font_size(18.0);
        },
        |_: On<bevy::ui_widgets::Activate>, mut net: ResMut<NetGame>| {
            net.token_choice = None;
            net.selected_source = None;
            net.touch();
        },
    );
}

impl NetGame {
    fn choose_move(&mut self, request: &SubmitNetMove) -> Option<SubmitMove> {
        match *request {
            SubmitNetMove::Choose(index) if self.token_choice.is_none() => {
                let (_, action) = self.moves.iter().find(|(i, _)| *i == index)?;
                if let Some(choice) = TokenChoice::new(index, action) {
                    self.token_choice = Some(choice);
                    self.touch();
                    return None;
                }
                Some(SubmitMove::index(index))
            }
            SubmitNetMove::Confirm(choice) if self.token_choice == Some(choice) => {
                self.token_choice = None;
                Some(SubmitMove {
                    tokens: Some(choice.count),
                    ..SubmitMove::index(choice.index)
                })
            }
            _ => None,
        }
    }
}

fn forward_submitted_moves(
    mut submitted: MessageReader<SubmitNetMove>,
    mut senders: Query<&mut MessageSender<SubmitMove>>,
    mut net: ResMut<NetGame>,
) {
    for request in submitted.read() {
        let Some(msg) = net.choose_move(request) else {
            continue;
        };
        for mut sender in &mut senders {
            sender.send::<ControlChannel>(msg.clone());
        }
        // Optimistic: hide the move list until the server answers with
        // fresh moves or a rejection.
        net.moves.clear();
        net.last_error = None;
        net.touch();
    }
}

/// Crude but effective: tear the whole screen down and rebuild it whenever
/// anything changed. Fine at the rate a board game changes.
fn rebuild_online_ui(
    mut commands: Commands,
    mut net: ResMut<NetGame>,
    draft: Res<TradeDraft>,
    roots: Query<Entity, With<OnlineUiRoot>>,
    theme: Res<LavaTheme>,
    settings: Res<NetworkSettings>,
) {
    if !net.dirty {
        return;
    }
    net.dirty = false;
    for root in roots.iter() {
        commands.entity(root).despawn();
    }

    // Right-side panel; the map view owns the rest of the screen.
    let mut ui = UIBuilder::new(commands, Some(theme.clone()));
    ui.component::<OnlineUiRoot>()
        .absolute_position()
        .right(px(0.0))
        .bottom(px(0.0))
        .component::<touch::ScrollPane>()
        .overflow_scroll_y()
        .width(px(PANEL_WIDTH))
        .height_percent(100.0)
        .display_flex()
        .flex_column()
        .align_items_start()
        .padding_all_px(14.0)
        .gap_px(8.0)
        // Without a backdrop the theme's yellow text sat straight on the map
        // and was unreadable. Same dark panel as the in-game phase HUDs.
        .bg_color(Color::srgba(0.05, 0.1, 0.15, 0.93));

    // ── Header ──────────────────────────────────────────────────────────
    let title = match (&net.seated_as, net.connected) {
        (Some((name, faction)), _) => format!("{name} — {faction}"),
        (None, true) => "Joining…".into(),
        (None, false) if net.last_error.is_some() => "Offline".into(),
        (None, false) => "Connecting…".into(),
    };
    ui.add_text_child(title, Some(TextStyle::size(28.0)));
    crate::menu::add_build_label(&mut ui);
    if let Some(phase) = &net.phase {
        ui.add_text_child(format!("Phase: {phase:?}"), Some(TextStyle::size(20.0)));
    }
    if let Some(error) = &net.last_error {
        ui.add_text_child(error.clone(), Some(TextStyle::size(16.0)));
        if !net.connected {
            ui.add_button_observe(
                "Reconnect",
                |b| {
                    b.size(px(220.0), px(44.0));
                },
                |_: On<bevy::ui_widgets::Activate>,
                 mut commands: Commands,
                 client: Option<Res<NetClient>>| {
                    if let Some(client) = client {
                        commands.entity(client.0).try_despawn();
                        commands.remove_resource::<NetClient>();
                    }
                    commands.run_system_cached(start_join);
                },
            );
        }
    }

    // ── Lobby (before the game starts) ──────────────────────────────────
    if net.phase.is_none()
        && let Some(lobby) = &net.lobby
    {
        ui.add_text_child(
            format!("Lobby — {} seats", lobby.seats_total),
            Some(TextStyle::size(22.0)),
        );
        if let Some(code) = &settings.game_code {
            ui.add_text_child(format!("Game code: {code}"), Some(TextStyle::size(20.0)));
        }
        if let Some(link) = settings.invite_link.clone() {
            ui.add_text_child(
                format!("Invite the others: {link}"),
                Some(TextStyle::size(16.0)),
            );
            ui.add_button_observe(
                "Copy invite link",
                |btn| {
                    btn.size(px(220.0), px(48.0)).font_size(18.0);
                },
                move |_: On<bevy::ui_widgets::Activate>,
                      clipboard: Option<ResMut<bevy::clipboard::Clipboard>>| {
                    if let Some(mut clipboard) = clipboard
                        && let Err(e) = clipboard.set_text(link.clone())
                    {
                        warn!("Could not copy the invite link: {e:?}");
                    }
                },
            );
        }
        for player in &lobby.players {
            let status = if player.connected { "[in]" } else { "[  ]" };
            ui.add_text_child(
                format!("{status} {} — {}", player.faction, player.name),
                Some(TextStyle::size(18.0)),
            );
        }
    }

    // ── Your moves ───────────────────────────────────────────────────────
    if let Some(choice) = net.token_choice {
        token_controls(&mut ui, &net, choice);
    } else if !net.moves.is_empty() && net.phase != Some(NetPhase::Trade) {
        ui.add_text_child("Your moves:", Some(TextStyle::size(20.0)));
        // Spatial hint: the map is the primary input; buttons are a fallback.
        let map_clickable = net
            .moves
            .iter()
            .any(|(_, m)| single_target_area(m).is_some() || move_endpoints(m).is_some());
        if map_clickable {
            let hint = match net.selected_source {
                Some(_) => "Tap or click a green target on the map (or empty sea to cancel).",
                None => "Tap or click a highlighted area on the map, or a button below.",
            };
            ui.add_text_child(hint, Some(TextStyle::size(14.0)));
        }
        let pages = net.moves.len().div_ceil(MOVES_PER_PAGE);
        if pages > 1 {
            let page = net.move_page;
            ui.add_button_observe(
                format!("More moves (page {} of {pages})", page + 1),
                |btn| {
                    btn.size(percent(100.), px(56.0)).font_size(16.0);
                },
                move |_: On<bevy::ui_widgets::Activate>, mut net: ResMut<NetGame>| {
                    net.move_page = (page + 1) % pages;
                    net.touch();
                },
            );
        }
        for (index, game_move) in net
            .moves
            .iter()
            .skip(net.move_page * MOVES_PER_PAGE)
            .take(MOVES_PER_PAGE)
        {
            let index = *index;
            let label = describe_net_move(game_move);
            ui.add_button_observe(
                label,
                |btn| {
                    btn.size(percent(100.), px(56.0)).font_size(16.0);
                },
                move |_: On<bevy::ui_widgets::Activate>,
                      mut writer: MessageWriter<SubmitNetMove>| {
                    writer.write(SubmitNetMove::Choose(index));
                },
            );
        }
    }

    // ── Hand ─────────────────────────────────────────────────────────────
    if !net.hand.is_empty() {
        let cards: Vec<String> = net
            .hand
            .iter()
            .map(|(card, count)| format!("{card} ×{count}"))
            .collect();
        ui.add_text_child(
            format!("Hand: {}", cards.join(", ")),
            Some(TextStyle::size(16.0)),
        );
    }

    // ── Trade ────────────────────────────────────────────────────────────
    if net.phase == Some(NetPhase::Trade) {
        trade::render(&mut ui, &net, &draft);
    } else if let Some(board) = &net.board {
        for player in &board.players {
            ui.add_text_child(
                format!(
                    "{} ({}) — stock {}, {} trade cards, {} civ cards",
                    player.name,
                    player.faction,
                    player.tokens_in_stock,
                    player.trade_card_count,
                    player.civ_cards.len()
                ),
                Some(TextStyle::size(15.0)),
            );
        }
    }

    // ── Leave ────────────────────────────────────────────────────────────
    ui.add_button_observe(
        "Leave game",
        |btn| {
            btn.size(px(200.0), px(48.0)).font_size(20.0);
        },
        |_: On<bevy::ui_widgets::Activate>, mut next_state: ResMut<NextState<GameState>>| {
            next_state.set(GameState::Menu);
        },
    );

    ui.build();
}

/// "2 Wine, 1 Grain + 3 hidden" style summary of one side of a trade offer.
fn describe_offer_side(guaranteed: &[(TradeCard, usize)], hidden_count: usize) -> String {
    let mut parts: Vec<String> = guaranteed
        .iter()
        .map(|(card, count)| format!("{count} {card}"))
        .collect();
    if hidden_count > 0 {
        parts.push(format!("{hidden_count} hidden"));
    }
    if parts.is_empty() {
        "nothing".to_string()
    } else {
        parts.join(", ")
    }
}

/// Appends what the hidden cards are said to be, if anything.
fn describe_claim(side: String, claimed: &[(TradeCard, usize)]) -> String {
    if claimed.is_empty() {
        return side;
    }
    let said: Vec<String> = claimed
        .iter()
        .map(|(card, n)| format!("{n} {card}"))
        .collect();
    format!("{side} (said to be {})", said.join(", "))
}

fn describe_net_move(game_move: &NetGameMove) -> String {
    match game_move {
        NetGameMove::PopulationExpansion { area, max_tokens } => {
            format!("Expand {area} (up to {max_tokens})")
        }
        NetGameMove::Movement {
            source,
            target,
            max_tokens,
        } => format!("Move {source} → {target} (up to {max_tokens})"),
        NetGameMove::ShipFerry {
            source,
            target,
            max_tokens,
        } => format!("Ferry {source} → {target} (up to {max_tokens})"),
        NetGameMove::AttackArea {
            source,
            target,
            max_tokens: _,
        } => format!("Attack {target} from {source}"),
        NetGameMove::AttackCity {
            source,
            target,
            max_tokens: _,
        } => format!("Attack city in {target} from {source}"),
        NetGameMove::EndMovement => "End movement".into(),
        NetGameMove::BuildCity { area } => format!("Build city in {area}"),
        NetGameMove::EndCityConstruction => "End city construction".into(),
        NetGameMove::EliminateCity { area, .. } => format!("Eliminate city in {area}"),
        NetGameMove::Trade(trade) => match trade {
            NetTradeMove::ProposeTrade { to, .. } => format!("Propose trade with {to}"),
            NetTradeMove::AcceptOrDeclineTrade { .. } => "Respond to trade offer".into(),
            NetTradeMove::AutoDeclineTrade { .. } => "Decline trade offer".into(),
            NetTradeMove::StopTrading => "Stop trading".into(),
            NetTradeMove::SettleTrade { .. } => "Settle trade".into(),
        },
        NetGameMove::AcquireCivCards { cards } => {
            let names: Vec<String> = cards.iter().map(std::string::ToString::to_string).collect();
            format!("Buy {}", names.join(" + "))
        }
        NetGameMove::DoneAcquiringCivCards => "Done buying civilization cards".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn losing_the_connection_clears_stale_actions() {
        let mut app = App::new();
        let client = app.world_mut().spawn_empty().id();
        app.insert_resource(NetClient(client))
            .insert_resource(NetGame {
                connected: true,
                moves: vec![(0, pop_exp(1))],
                trade: TradeOffersView {
                    round: 2,
                    ..default()
                },
                ..default()
            })
            .add_systems(Update, detect_disconnect);
        app.update();
        let net = app.world().resource::<NetGame>();
        assert!(!net.connected && net.moves.is_empty() && net.trade.round == 0);
        assert!(net.last_error.is_some() && net.dirty);
    }

    #[test]
    fn online_map_fits_beside_panel_after_rotation() {
        for size in [
            Vec2::new(390., 844.),
            Vec2::new(1024.0, 768.0),
            Vec2::new(768.0, 1024.0),
            Vec2::new(1920.0, 720.0),
        ] {
            let (camera, scale) = map_frame(size);
            let center = size * 0.5 + (MAP_CENTER - camera).truncate() * Vec2::new(1., -1.) / scale;
            let half = MAP_SIZE * 0.5 / scale;
            assert!(center.x >= half.x && center.x + half.x <= board_size(size).x);
            assert!(center.y >= half.y && center.y + half.y <= board_size(size).y);
        }
    }

    #[test]
    fn map_taps_require_an_uninterrupted_single_finger_release() {
        use TouchPhase::{Canceled, Ended, Moved, Started};
        let mut tap = MapTap::default();
        let mut send = |id, phase, x| {
            tap.update(
                &TouchInput {
                    id,
                    phase,
                    position: Vec2::new(x, 20.0),
                    window: Entity::PLACEHOLDER,
                    force: None,
                },
                Vec2::splat(500.0),
            )
        };
        assert_eq!(send(1, Started, 100.0), None);
        assert_eq!(send(1, Ended, 104.0), Some(Vec2::new(104.0, 20.0)));
        send(1, Started, 100.0);
        send(1, Moved, 140.0);
        assert_eq!(send(1, Ended, 100.0), None);
        send(1, Started, 501.0);
        assert_eq!(send(1, Ended, 499.0), None);
        send(1, Started, 100.0);
        send(2, Started, 120.0);
        assert_eq!(send(2, Ended, 120.0), None);
        assert_eq!(send(1, Ended, 100.0), None);
        send(1, Started, 100.0);
        assert_eq!(send(1, Canceled, 100.0), None);
    }

    fn pop_exp(area: i32) -> NetGameMove {
        NetGameMove::PopulationExpansion {
            area: AreaId(area),
            max_tokens: 1,
        }
    }
    fn movement(source: i32, target: i32) -> NetGameMove {
        NetGameMove::Movement {
            source: AreaId(source),
            target: AreaId(target),
            max_tokens: 3,
        }
    }

    #[test]
    fn token_choice_is_bounded_and_confirmed_once() {
        let mut net = NetGame {
            moves: vec![(7, movement(3, 4)), (8, NetGameMove::EndMovement)],
            ..default()
        };
        assert!(net.choose_move(&SubmitNetMove::Choose(7)).is_none());
        let mut choice = net.token_choice.unwrap();
        assert_eq!(choice.count, 2);
        assert!(net.choose_move(&SubmitNetMove::Choose(8)).is_none());
        choice.adjust(5);
        assert_eq!(choice.count, 3);
        choice.adjust(-5);
        assert_eq!(choice.count, 1);
        assert!(net.choose_move(&SubmitNetMove::Confirm(choice)).is_none());
        net.token_choice = Some(choice);
        let confirm = SubmitNetMove::Confirm(choice);
        let msg = net.choose_move(&confirm).unwrap();
        assert_eq!((msg.move_index, msg.tokens), (7, Some(1)));
        assert!(net.choose_move(&confirm).is_none());
        assert_eq!(
            net.choose_move(&SubmitNetMove::Choose(8)),
            Some(SubmitMove::index(8))
        );
    }

    #[test]
    fn single_area_move_submits_on_click() {
        let moves = vec![(4, pop_exp(10)), (7, pop_exp(20))];
        assert_eq!(
            resolve_map_click(&moves, None, Some(AreaId(20))),
            ClickOutcome::Submit(7)
        );
    }

    #[test]
    fn clicking_irrelevant_area_does_nothing() {
        let moves = vec![(4, pop_exp(10))];
        // Area 99 is neither a single-target nor a movement source.
        assert_eq!(
            resolve_map_click(&moves, None, Some(AreaId(99))),
            ClickOutcome::Nothing
        );
    }

    #[test]
    fn first_movement_click_selects_source() {
        let moves = vec![(1, movement(5, 6)), (2, movement(5, 7))];
        assert_eq!(
            resolve_map_click(&moves, None, Some(AreaId(5))),
            ClickOutcome::SetSource(Some(AreaId(5)))
        );
    }

    #[test]
    fn second_movement_click_submits_matching_target() {
        let moves = vec![(1, movement(5, 6)), (2, movement(5, 7))];
        assert_eq!(
            resolve_map_click(&moves, Some(AreaId(5)), Some(AreaId(7))),
            ClickOutcome::Submit(2)
        );
    }

    #[test]
    fn clicking_another_source_switches_selection() {
        let moves = vec![(1, movement(5, 6)), (2, movement(8, 9))];
        assert_eq!(
            resolve_map_click(&moves, Some(AreaId(5)), Some(AreaId(8))),
            ClickOutcome::SetSource(Some(AreaId(8)))
        );
    }

    #[test]
    fn clicking_invalid_target_clears_selection() {
        let moves = vec![(1, movement(5, 6))];
        // Area 42 is not a target of source 5 and not itself a source.
        assert_eq!(
            resolve_map_click(&moves, Some(AreaId(5)), Some(AreaId(42))),
            ClickOutcome::SetSource(None)
        );
    }

    #[test]
    fn clicking_empty_sea_cancels_source_but_is_otherwise_inert() {
        let moves = vec![(1, movement(5, 6))];
        assert_eq!(
            resolve_map_click(&moves, Some(AreaId(5)), None),
            ClickOutcome::SetSource(None)
        );
        assert_eq!(resolve_map_click(&moves, None, None), ClickOutcome::Nothing);
    }

    #[test]
    fn single_area_takes_priority_over_movement_source() {
        // A build-city target that is also (hypothetically) a movement source
        // resolves as the direct single-area submit.
        let moves = vec![
            (3, NetGameMove::BuildCity { area: AreaId(12) }),
            (4, movement(12, 13)),
        ];
        assert_eq!(
            resolve_map_click(&moves, None, Some(AreaId(12))),
            ClickOutcome::Submit(3)
        );
    }
}
