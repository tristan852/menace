//! Live player/entity state that both the bot loop and the browser read.

use std::collections::HashMap;

pub type Uuid = u128;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec3 {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

impl Vec3 {
    pub const fn new(x: f64, y: f64, z: f64) -> Vec3 {
        Vec3 { x, y, z }
    }
    pub fn distance_to(&self, other: Vec3) -> f64 {
        let dx = self.x - other.x;
        let dy = self.y - other.y;
        let dz = self.z - other.z;
        (dx * dx + dy * dy + dz * dz).sqrt()
    }
    pub fn horizontal_distance_to(&self, other: Vec3) -> f64 {
        let dx = self.x - other.x;
        let dz = self.z - other.z;
        (dx * dx + dz * dz).sqrt()
    }
    pub fn block(&self) -> (i32, i32, i32) {
        (
            self.x.floor() as i32,
            self.y.floor() as i32,
            self.z.floor() as i32,
        )
    }
}

/// What the player wants to do this tick.  The browser fills this in from
/// keyboard state; a Rust program can set it directly.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Input {
    /// -1..1, positive is forward
    pub forward: f32,
    /// -1..1, positive is right (strafe)
    pub strafe: f32,
    pub jump: bool,
    pub sneak: bool,
    pub sprint: bool,
    /// absolute yaw in degrees (0 = +Z / south). `None` keeps the current one
    pub yaw: Option<f32>,
    pub pitch: Option<f32>,
}

impl Input {
    pub fn new(forward: f32, strafe: f32) -> Input {
        Input {
            forward,
            strafe,
            ..Default::default()
        }
    }

    pub fn is_idle(&self) -> bool {
        self.forward.abs() < 1e-3
            && self.strafe.abs() < 1e-3
            && !self.jump
            && !self.sneak
            && self.yaw.is_none()
            && self.pitch.is_none()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ItemStack {
    /// 0 means empty
    pub item_id: i32,
    pub count: i8,
}

impl ItemStack {
    pub fn is_empty(&self) -> bool {
        self.item_id == 0 || self.count == 0
    }
}

/// The player inventory (window 0) as the server numbers it: 0 is the
/// crafting result, 1–4 the crafting grid, 5–8 armor (boots, leggings,
/// chestplate, helmet), 9–35 the main inventory, 36–44 the hotbar and 45 the
/// off-hand slot.
pub const PLAYER_INVENTORY_SLOTS: usize = 46;

/// A container the bot currently has open (chest, furnace, crafting table…).
/// Window id 0 is the player inventory and never becomes a `Container`; every
/// other window arrives through `Open Screen` and is filled in by
/// `Set Container Content` / `Set Container Slot` as the server sends it.
#[derive(Clone, Debug)]
pub struct Container {
    pub window_id: u8,
    /// numeric menu id (`Registries::menu_id` maps it to a name)
    pub menu_type: i32,
    /// title as the server sent it, e.g. "Chest"
    pub title: String,
    /// the server's revision counter; repeated in `Click Container`
    pub state_id: i32,
    /// slots in the server's numbering for this window
    pub slots: Vec<ItemStack>,
}

impl Container {
    /// First item in the container matching an item id, as `Some((slot, stack))`.
    pub fn find(&self, item_id: i32) -> Option<(usize, ItemStack)> {
        self.slots
            .iter()
            .enumerate()
            .find(|(_, stack)| stack.item_id == item_id && !stack.is_empty())
            .map(|(i, stack)| (i, *stack))
    }

    /// Total item count of one item id across all slots.
    pub fn count_of(&self, item_id: i32) -> i64 {
        self.slots
            .iter()
            .filter(|stack| stack.item_id == item_id)
            .map(|stack| stack.count.max(0) as i64)
            .sum()
    }
}

#[derive(Clone, Debug)]
pub struct PlayerState {
    pub entity_id: i32,
    pub uuid: Option<Uuid>,
    pub username: String,
    pub position: Vec3,
    pub velocity: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub on_ground: bool,
    pub health: f32,
    pub food: i32,
    pub saturation: f32,
    pub gamemode: u8,
    pub dimension: String,
    pub dimension_type: String,
    pub world_time: i64,
    /// The server's total day counter from `Time Update` — drives the moon
    /// phase shown by the web viewer.
    pub world_age: i64,
    /// The block the bot is currently digging in survival mode, with progress
    /// 0..1 — the web viewer draws the matching crack overlay from it.
    pub digging: Option<(i32, i32, i32, f32)>,
    /// Block being broken by another entity (not the bot), with stage 0-9.
    /// None when no entity is breaking a block.
    pub breaking_block: Option<(i32, i32, i32, u8)>,
    // Weather state
    pub raining: bool,
    pub rain_level: f32,
    pub thundering: bool,
    pub thunder_level: f32,
    pub held_slot: i8,
    pub xp_level: i32,
    pub alive: bool,
    pub flying: bool,
    pub sprinting: bool,
    pub sneaking: bool,
    pub hotbar: [ItemStack; 9],
    /// The full player inventory (window 0) in the server's slot numbering —
    /// armor, crafting grid, main inventory, hotbar and off-hand.  `hotbar`
    /// mirrors slots 36–44 for convenience.
    pub inventory: Vec<ItemStack>,
    /// The container the bot currently has open, if any (`Open Screen`).
    pub container: Option<Container>,
    pub view_distance: i32,
    /// Last `Set Default Spawn Position`, if the server sent one.
    pub spawn: Option<Vec3>,
    pub connected: bool,
    /// true once the server has told us where we are
    pub has_position: bool,
    /// monotonically increasing tick counter of the client loop
    pub tick: u64,
    pub ping: i64,
    /// Kind of the active click order: "" when idle, else "move", "attack", "use".
    pub task: String,
    /// Human-readable target of the active order (entity kind, block name…).
    pub task_detail: String,
    /// The last thing the bot wants the user to see ("arrived", "opened Chest"…).
    pub notice: String,
    /// Bumped on every new notice so a client can show each one once.
    pub notice_seq: u64,
}

impl Default for PlayerState {
    fn default() -> Self {
        PlayerState {
            entity_id: 0,
            uuid: None,
            username: String::new(),
            position: Vec3::default(),
            velocity: Vec3::default(),
            yaw: 0.0,
            pitch: 0.0,
            on_ground: false,
            health: 20.0,
            food: 20,
            saturation: 5.0,
            gamemode: 0,
            dimension: "minecraft:overworld".into(),
            dimension_type: "minecraft:overworld".into(),
            world_time: 0,
            world_age: 0,
            digging: None,
            breaking_block: None,
            raining: false,
            rain_level: 0.0,
            thundering: false,
            thunder_level: 0.0,
            held_slot: 0,
            xp_level: 0,
            alive: true,
            flying: false,
            sprinting: false,
            sneaking: false,
            hotbar: [ItemStack::default(); 9],
            inventory: vec![ItemStack::default(); PLAYER_INVENTORY_SLOTS],
            container: None,
            view_distance: 8,
            spawn: None,
            connected: false,
            has_position: false,
            tick: 0,
            ping: 0,
            task: String::new(),
            task_detail: String::new(),
            notice: String::new(),
            notice_seq: 0,
        }
    }
}

impl PlayerState {
    /// Eye position (1.62 blocks above the feet, 1.27 when sneaking).
    pub fn eye(&self) -> Vec3 {
        Vec3::new(
            self.position.x,
            self.position.y + if self.sneaking { 1.27 } else { 1.62 },
            self.position.z,
        )
    }

    pub fn held_item(&self) -> ItemStack {
        self.hotbar
            .get(self.held_slot.clamp(0, 8) as usize)
            .copied()
            .unwrap_or_default()
    }
}

#[derive(Clone, Debug, Default)]
pub struct PlayerInfo {
    pub uuid: Uuid,
    pub name: String,
    pub gamemode: u8,
    pub latency: i32,
    pub display_name: Option<String>,
    pub listed: bool,
}

#[derive(Clone, Debug)]
pub struct Entity {
    pub id: i32,
    pub uuid: Option<Uuid>,
    /// registry id of the entity type
    pub kind: i32,
    pub kind_name: String,
    pub position: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub velocity: Vec3,
    pub head_yaw: f32,
    pub on_ground: bool,
    /// true for `Spawn Player` entities
    pub is_player: bool,
    /// Raw item ids for `[boots, leggings, chestplate, helmet]` (0 = empty).
    pub armor: [i32; 4],
}

impl Entity {
    pub fn new(id: i32) -> Entity {
        Entity {
            id,
            uuid: None,
            kind: -1,
            kind_name: "unknown".into(),
            position: Vec3::default(),
            yaw: 0.0,
            pitch: 0.0,
            velocity: Vec3::default(),
            head_yaw: 0.0,
            on_ground: true,
            is_player: false,
            armor: [0; 4],
        }
    }
}

#[derive(Clone, Debug)]
pub struct ChatEntry {
    /// server tick/sequence number, used by the browser for ordering
    pub seq: u64,
    pub plain: String,
    pub raw_json: String,
    pub sender: Option<Uuid>,
    /// The sender's tab-list name, resolved from `sender` when possible.  This
    /// is what the browser shows; `sender` alone is just a uuid.
    pub sender_name: Option<String>,
    pub overlay: bool,
}

/// A snapshot the gateway can serialise without holding a lock for long.
#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub player: PlayerState,
    pub entities: HashMap<i32, Entity>,
    pub players: HashMap<Uuid, PlayerInfo>,
    pub world_time: i64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn input_idle_detection() {
        assert!(Input::default().is_idle());
        assert!(!Input::new(1.0, 0.0).is_idle());
    }

    #[test]
    fn eye_height_follows_sneaking() {
        let mut p = PlayerState::default();
        p.position = Vec3::new(0.0, 64.0, 0.0);
        assert!((p.eye().y - 65.62).abs() < 1e-9);
        p.sneaking = true;
        assert!((p.eye().y - 65.27).abs() < 1e-9);
    }

    #[test]
    fn horizontal_distance() {
        let a = Vec3::new(0.0, 100.0, 0.0);
        let b = Vec3::new(3.0, 0.0, 4.0);
        assert!((a.horizontal_distance_to(b) - 5.0).abs() < 1e-9);
    }
}
