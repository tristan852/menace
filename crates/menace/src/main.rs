//! The `menace` command line client.
//!
//! Connects to a Minecraft server and either serves the browser client or runs
//! headless with a small REPL.
#![forbid(unsafe_code)]

use std::sync::Arc;
use std::time::Duration;

use menace_bot::{Auth, Bot, BotConfig, ClickMode, Event, Face, Input, ProtocolVersion};

const DEFAULT_PORT: u16 = 8080;

struct Options {
    server: String,
    /// None = take the default ("Menace"); the Microsoft profile name wins
    /// in online mode (a warning is printed if it is ignored).
    username: Option<String>,
    port: u16,
    headless: bool,
    online: bool,
    client_id: Option<String>,
    view_distance: Option<i8>,
    /// Clear the saved Microsoft session and exit.
    logout: bool,
    /// Ignore any saved session and run the device-code flow again.
    fresh_signin: bool,
    /// Command (without the leading slash) to run once the world is joined,
    /// e.g. `--join "play arcade_dropper"` on a lobby server.
    join: Option<String>,
    /// Seconds to wait before the join command is sent.
    join_delay: u64,
    /// Seconds to wait for the server's Join Game after login succeeds.
    join_timeout: u64,
}

impl Default for Options {
    fn default() -> Options {
        Options {
            server: "127.0.0.1:25565".into(),
            username: None,
            port: DEFAULT_PORT,
            headless: false,
            online: false,
            client_id: None,
            view_distance: None,
            logout: false,
            fresh_signin: false,
            join: None,
            join_delay: 5,
            join_timeout: 20,
        }
    }
}

fn usage() -> String {
    format!(
        "\
menace {version} — a Minecraft Java Edition client in Rust

USAGE:
    menace [OPTIONS]

OPTIONS:
    -s, --server <HOST:PORT>   server to join            [default: 127.0.0.1:25565]
    -u, --username <NAME>      account name              [default: Menace]
    -p, --port <PORT>          browser UI port           [default: {port}]
        --online               use a Microsoft account (device code sign-in,
                               remembered for later runs)
        --fresh-signin         ignore the saved session and sign in again
        --logout               forget the saved session and exit
        --client-id <ID>       Entra ID (Azure AD) app client ID for --online
                               (or set MENACE_CLIENT_ID, or put {{\"client_id\":
                               \"...\"}} in ~/.config/menace/config.json)
        --join <COMMAND>       run this server command after joining, e.g.
                               --join \"play arcade_dropper\" (no leading slash)
        --join-delay <SECS>    delay before --join is sent   [default: 5]
        --join-timeout <SECS>  wait for the server's Join Game [default: 20]
        --view-distance <N>    request a smaller view distance
        --headless             no browser UI, run a REPL on stdin
    -h, --help                 print this help
    -V, --version              print the version

EXAMPLES:
    menace --server play.example.net:25565 --username Steve
    menace --headless --server 127.0.0.1:25565
    menace --online --client-id 9ea3e... --server play.example.net:25565
    menace --online --server hypixel.net --join \"play arcade_dropper\"

The browser UI is served on http://localhost:<PORT>/ — click to capture the
mouse and play.  While it runs the process also exposes a JSON status endpoint
at /api/status and a WebSocket at /ws.
",
        version = env!("CARGO_PKG_VERSION"),
        port = DEFAULT_PORT
    )
}

fn parse_args() -> Result<Options, String> {
    let mut options = Options::default();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = |name: &str| -> Result<String, String> {
            args.next()
                .ok_or_else(|| format!("{name} needs a value"))
        };
        match arg.as_str() {
            "-h" | "--help" => {
                print!("{}", usage());
                std::process::exit(0);
            }
            "-V" | "--version" => {
                println!("menace {}", env!("CARGO_PKG_VERSION"));
                std::process::exit(0);
            }
            "-s" | "--server" => options.server = value("--server")?,
            "-u" | "--username" => options.username = Some(value("--username")?),
            "-p" | "--port" => {
                options.port = value("--port")?
                    .parse()
                    .map_err(|_| "--port must be a number".to_string())?
            }
            "--online" => options.online = true,
            "--client-id" => options.client_id = Some(value("--client-id")?),
            "--logout" => options.logout = true,
            "--fresh-signin" => options.fresh_signin = true,
            "--join" => options.join = Some(value("--join")?),
            "--join-delay" => {
                options.join_delay = value("--join-delay")?
                    .parse()
                    .map_err(|_| "--join-delay must be a number of seconds".to_string())?
            }
            "--join-timeout" => {
                options.join_timeout = value("--join-timeout")?
                    .parse()
                    .map_err(|_| "--join-timeout must be a number of seconds".to_string())?
            }
            "--headless" => options.headless = true,
            "--protocol" => {
                // only 1.20.1 is spoken today; accept the number for clarity
                let number: i32 = value("--protocol")?
                    .parse()
                    .map_err(|_| "--protocol must be a number".to_string())?;
                if number != 763 {
                    return Err(format!(
                        "protocol {number} is not supported yet (this client speaks 763 = 1.20.1)"
                    ));
                }
            }
            "--view-distance" => {
                options.view_distance = Some(
                    value("--view-distance")?
                        .parse()
                        .map_err(|_| "--view-distance must be a number (1-32)".to_string())?,
                )
            }
            other => return Err(format!("unknown argument: {other}")),
        }
    }
    Ok(options)
}

fn main() {
    let options = match parse_args() {
        Ok(options) => options,
        Err(message) => {
            eprintln!("menace: {message}\n");
            eprint!("{}", usage());
            std::process::exit(2);
        }
    };

    if let Err(message) = run(options) {
        eprintln!("menace: {message}");
        std::process::exit(1);
    }
}

/// Where the optional config file lives (`$MENACE_CONFIG_FILE` or
/// `$XDG_CONFIG_HOME/menace/config.json`, else `$HOME/.config/menace/config.json`).
fn config_path() -> Option<std::path::PathBuf> {
    if let Some(p) = std::env::var_os("MENACE_CONFIG_FILE") {
        return Some(std::path::PathBuf::from(p));
    }
    let base = match std::env::var_os("XDG_CONFIG_HOME") {
        Some(p) if !p.is_empty() => std::path::PathBuf::from(p),
        _ => std::path::PathBuf::from(std::env::var_os("HOME")?).join(".config"),
    };
    Some(base.join("menace").join("config.json"))
}

/// Client id resolution order: `--client-id`, `MENACE_CLIENT_ID`, then the
/// `client_id` field of the config file.
fn resolve_client_id(flag: &Option<String>) -> Result<String, String> {
    if let Some(id) = flag {
        return Ok(id.clone());
    }
    if let Ok(id) = std::env::var("MENACE_CLIENT_ID") {
        if !id.is_empty() {
            return Ok(id);
        }
    }
    if let Some(path) = config_path() {
        if let Ok(text) = std::fs::read_to_string(&path) {
            if let Ok(json) = menace_json::Json::parse(&text) {
                if let Some(id) = json.get("client_id").and_then(menace_json::Json::as_str) {
                    if !id.is_empty() {
                        return Ok(id.to_string());
                    }
                }
            }
        }
    }
    Err(client_id_help())
}

fn run(options: Options) -> Result<(), String> {
    println!("menace {} — Minecraft Java Edition client", env!("CARGO_PKG_VERSION"));

    if options.logout {
        let path = menace_auth::default_session_path()
            .ok_or_else(|| "no session file location available (set HOME)".to_string())?;
        if menace_auth::logout(&path) {
            println!("  forgot saved Microsoft session at {}", path.display());
        } else {
            println!("  no saved Microsoft session at {}", path.display());
        }
        return Ok(());
    }

    println!("  server   {}", options.server);

    // Resolve the Microsoft account up front — there is no point connecting
    // to the server (or printing its address) if the account cannot be
    // resolved.
    let mut auth = Auth::Offline;
    let mut username = options.username.clone().unwrap_or_else(|| "Menace".into());
    if options.online {
        let client_id = resolve_client_id(&options.client_id)?;
        let session_path = menace_auth::default_session_path()
            .ok_or_else(|| "no session file location available (set HOME)".to_string())?;
        if options.fresh_signin {
            let _ = menace_auth::logout(&session_path);
        }
        let started = std::time::Instant::now();
        let mut polls = 0usize;
        let had_session = menace_auth::load_session(&session_path).ok().flatten().is_some();
        let account = menace_auth::ensure_account(
            &client_id,
            &session_path,
            |dc| {
                println!("Microsoft login — sign in in your browser:");
                println!("  1. open {}", dc.verification_uri);
                println!("  2. enter the code: {}", dc.user_code);
                println!("  3. wait for this terminal (expires in {}s)", dc.expires_in);
                println!();
                println!("waiting for sign-in...");
            },
            || {
                polls += 1;
                if polls % 10 == 1 {
                    println!("  waiting… ({:.0}s)", started.elapsed().as_secs_f64());
                }
            },
        )
        .map_err(|e| format!("Microsoft sign-in failed: {e}"))?;
        println!(
            "  session  {} (saved for next time)",
            if had_session { "renewed" } else { "new" }
        );
        println!(
            "  auth     Microsoft{}",
            if had_session { " (saved session renewed)" } else { " (device code, remembered)" }
        );

        if let Some(flag) = &options.username {
            if flag != &account.username {
                println!(
                    "  note  --username '{flag}' is ignored in online mode; joining as '{}'",
                    account.username
                );
            }
        }
        println!("  account {} ({})", account.username, account.uuid_with_dashes());
        auth = Auth::Microsoft {
            access_token: account.access_token,
            uuid: account.uuid,
        };
        username = account.username;
    }

    println!("  username {username}");

    let mut config = BotConfig {
        address: options.server.clone(),
        username,
        protocol: ProtocolVersion::V1_20_1,
        auth,
        join_timeout: Duration::from_secs(options.join_timeout),
        ..Default::default()
    };
    if let Some(distance) = options.view_distance {
        config.view_distance = distance;
    }

    let bot = Arc::new(Bot::connect(config).map_err(|e| e.to_string())?);
    let state = bot.state();
    println!(
        "  joined   {} as {} (entity {}, gamemode {}, {} chunks)",
        state.dimension,
        state.username,
        state.entity_id,
        state.gamemode,
        bot.world().chunk_count()
    );

    // Optional auto-join: e.g. `--join "play arcade_dropper"` a few seconds
    // after landing in a lobby.
    if let Some(command) = options.join.clone() {
        let bot2 = Arc::clone(&bot);
        let delay = options.join_delay;
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(delay));
            println!("[join] running /{command}");
            bot2.perform(command);
        });
    }

    if options.headless {
        return repl(bot);
    }

    let gateway = menace_gateway::Gateway::start(
        &format!("0.0.0.0:{}", options.port),
        Arc::clone(&bot),
    )
    .map_err(|e| format!("cannot listen on port {}: {e}", options.port))?;

    println!();
    println!("  ▶  play at {}", gateway.url());
    println!("     status  {}/api/status", gateway.url());
    println!("     (ctrl-c to quit)");
    println!();

    // print chat and notable events while the browser does the work
    loop {
        match bot.next_event_timeout(Duration::from_millis(500)) {
            Some(Event::Chat(entry)) if !entry.plain.is_empty() => {
                println!("[chat] {}", entry.plain);
            }
            Some(Event::Disconnected { reason }) => {
                println!("disconnected: {reason}");
                return Ok(());
            }
            Some(_) => {}
            None => {
                if !bot.is_connected() {
                    println!("connection closed");
                    return Ok(());
                }
            }
        }
    }
}

/// The exact registration instructions shown when the user didn't pass any
/// client ID. Menace never ships a default Entra ID app.
fn client_id_help() -> String {
    String::from(
        "Microsoft online mode needs a client ID. Menace does not ship one — you must register\n\
         your own Entra ID (Azure AD) app (about 5 minutes):\n\
\n\
         1. Open https://portal.azure.microsoft.com/ and create an app registration\n\
            (App registrations > New registration).\n\
         2. In \"Supported account types\" pick \"Personal Microsoft accounts only\".\n\
            XboxLive.signin only works with consumer accounts; work/school\n\
            accounts are rejected either way.\n\
         3. In Authentication > Advanced settings, set \"Allow public client\n\
            flows\" to \"Yes\" — without this, the device-code flow is refused.\n\
         4. No redirect URI and no client secret are needed (public-client flow).\n\
         5. Apps created after May 2023 must request Minecraft API approval via\n\
            https://aka.ms/mce-reviewappid and wait for Mojang to approve the app\n\
            before the Minecraft API will work.\n\
         6. Copy the app's \"Application (client) ID\" and pass it with --client-id <ID>,\n\
            or set MENACE_CLIENT_ID=<ID>.\n\
\n\
         See README.md > Microsoft online mode for the full walkthrough.",
    )
}

/// A tiny REPL for headless use, mostly so the library is easy to poke at by
/// hand.  Each line is a command:
///
/// ```text
/// say hello            dig 12 -60 4          place 12 -61 4 top
/// goto 100 200         look 90 0            input w
/// stop                 status
/// ```
fn repl(bot: Arc<Bot>) -> Result<(), String> {
    println!();
    println!("headless — type 'help' for commands, ctrl-d to quit");
    let stdin = std::io::stdin();
    loop {
        // events first, so chat shows up between inputs
        while let Some(event) = bot.poll_event() {
            match event {
                Event::Chat(entry) => println!("[chat] {}", entry.plain),
                Event::Died { message } => {
                    println!("[event] you died{}", message.map(|m| format!(": {m}")).unwrap_or_default())
                }
                Event::Respawned => println!("[event] respawned"),
                Event::Disconnected { reason } => {
                    println!("[event] disconnected: {reason}");
                    return Ok(());
                }
                other => println!("[event] {other:?}"),
            }
        }

        let mut line = String::new();
        match stdin.read_line(&mut line) {
            Ok(0) => return Ok(()),
            Ok(_) => {}
            Err(e) => return Err(e.to_string()),
        }
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let mut parts = line.split_whitespace();
        let command = parts.next().unwrap_or("");
        let args: Vec<&str> = parts.collect();
        let number = |index: usize| -> Option<f64> { args.get(index)?.parse().ok() };

        match command {
            "help" | "?" => {
                println!("say <text>      send a chat message");
                println!("cmd <command>   run a server command (no leading slash)");
                println!("goto <x> <z>    walk to a position");
                println!("dig <x> <y> <z> break a block");
                println!("place <x> <y> <z> [top|bottom|north|south|west|east]");
                println!("look <yaw> <pitch>");
                println!("input <w|a|s|d> [stop]");
                println!("jump | respawn | status | players | time | pos | entities | velocity | look | health | weather | abilities | dimension | biome | help | stats | compass | block | chunk | spawn | tp <x> <y> <z> | say <message> | /<command> | clear | version | light | summary | stop");
                println!("slot <0-8>      select a hotbar slot");
                println!("use             right-click with the held item (opens menus)");
                println!("block <x> <y> <z>   which block is at a position");
                println!("scan <name> [r]     nearest blocks by name, e.g. scan log");
                println!("inv             list your inventory");
                println!("container       show the open container / your inventory");
                println!("click <slot> [left|right|shift|drop|dropall]");
                println!("close           close the open container");
            }
            "say" => bot.say(args.join(" ")),
            "goto" => match (number(0), number(1)) {
                (Some(x), Some(z)) => bot.goto(x, z),
                _ => println!("usage: goto <x> <z>"),
            },
            "dig" => match (number(0), number(1), number(2)) {
                (Some(x), Some(y), Some(z)) => bot.break_block(x as i32, y as i32, z as i32),
                _ => println!("usage: dig <x> <y> <z>"),
            },
            "place" => {
                let face = match args.get(3).copied().unwrap_or("top") {
                    "bottom" | "down" => Face::Bottom,
                    "north" => Face::North,
                    "south" => Face::South,
                    "west" => Face::West,
                    "east" => Face::East,
                    _ => Face::Top,
                };
                match (number(0), number(1), number(2)) {
                    (Some(x), Some(y), Some(z)) => {
                        bot.place_block(x as i32, y as i32, z as i32, face)
                    }
                    _ => println!("usage: place <x> <y> <z> [face]"),
                }
            }
            "look" => {
                let yaw = number(0).unwrap_or(0.0) as f32;
                let pitch = number(1).unwrap_or(0.0) as f32;
                bot.look(yaw, pitch);
            }
            "health" => {
                let state = bot.state();
                let hearts = (state.health / 2.0).ceil() as i32;
                let half_hearts = (state.health % 2.0 > 0.5) as i32;
                let food_drums = (state.food / 2) as i32;
                let food_half = (state.food % 2) as i32;
                
                println!("Health: {:.1}/20 ({} hearts{})", state.health, hearts, if half_hearts > 0 { " + half" } else { "" });
                println!("Food: {}/20 ({} drums{})", state.food, food_drums, if food_half > 0 { " + half" } else { "" });
                println!("Saturation: {:.1}", state.saturation);
                println!("XP Level: {}", state.xp_level);
                
                if state.health <= 6.0 {
                    println!("⚠ Low health!");
                }
                if state.food <= 6 {
                    println!("⚠ Low food!");
                }
            }
            "weather" => {
                let state = bot.state();
                let time_of_day = state.world_time % 24000;
                let day = state.world_time / 24000;
                
                // Determine time period
                let period = match time_of_day {
                    0..=5999 => "Morning/Sunrise",
                    6000..=11999 => "Day",
                    12000..=13799 => "Evening/Sunset",
                    13800..=23999 => "Night",
                    _ => "Unknown"
                };
                
                // Calculate hours and minutes
                let hours = (time_of_day / 1000 + 6) % 24;
                let minutes = ((time_of_day % 1000) * 60 / 1000) as i32;
                
                println!("Time: Day {}, {:02}:{:02} ({})", day, hours, minutes, period);
                println!("World Age: {} ticks ({:.1} days)", state.world_time, state.world_time as f64 / 24000.0);
                
                // Weather information
                if state.raining {
                    println!("Weather: Raining (level: {:.0}%)", state.rain_level * 100.0);
                    if state.thundering {
                        println!("  Thunderstorm! (level: {:.0}%)", state.thunder_level * 100.0);
                    }
                } else {
                    println!("Weather: Clear");
                }
            }
            "abilities" => {
                let state = bot.state();
                let gm_name = match state.gamemode {
                    0 => "Survival",
                    1 => "Creative",
                    2 => "Adventure",
                    3 => "Spectator",
                    _ => "Unknown"
                };
                
                println!("Gamemode: {} ({})", state.gamemode, gm_name);
                println!("Can fly: {}", state.gamemode == 1 || state.gamemode == 3);
                println!("Flying: {}", state.flying);
                println!("Invulnerable: {}", state.gamemode == 1 || state.gamemode == 3);
                println!("Can break blocks: {}", state.gamemode != 2);
                println!("Can place blocks: {}", state.gamemode != 2);
            }
            "dimension" => {
                let state = bot.state();
                println!("Dimension: {}", state.dimension);
                println!("Dimension Type: {}", state.dimension_type);
                
                if let Some(spawn) = state.spawn {
                    println!("Spawn Point: ({:.1}, {:.1}, {:.1})", spawn.x, spawn.y, spawn.z);
                } else {
                    println!("Spawn Point: Not set");
                }
                
                // Show view distance
                println!("View Distance: {} chunks", state.view_distance);
            }
            "biome" => {
                let state = bot.state();
                let (bx, by, bz) = (
                    state.position.x.floor() as i32,
                    state.position.y.floor() as i32,
                    state.position.z.floor() as i32
                );
                
                // Note: Biome tracking not yet implemented
                // This would require parsing biome data from chunks
                println!("Biome: Not tracked yet (requires chunk biome data parsing)");
                println!("Position: ({}, {}, {})", bx, by, bz);
            }
            "help" => {
                println!("Available commands:");
                println!("  Movement:");
                println!("    forward, back, left, right, jump, sprint, stop_sprint");
                println!("    look <yaw> <pitch>");
                println!("  Actions:");
                println!("    dig <x> <y> <z>, place <x> <y> <z> <face>");
                println!("    attack <entity_id>, use, respawn");
                println!("    slot <0-8>, swap_hand");
                println!("  Info:");
                println!("    status, pos, players, entities, inv");
                println!("    time, weather, health, dimension, biome");
                println!("    velocity, look, abilities");
                println!("  Other:");
                println!("    stop, quit, exit");
            }
            "stats" => {
                let state = bot.state();
                let world = bot.world();
                
                println!("=== Bot Statistics ===");
                println!("Position: ({:.1}, {:.1}, {:.1})", 
                    state.position.x, state.position.y, state.position.z);
                println!("Health: {:.1}/20, Food: {}/20, XP Level: {}", 
                    state.health, state.food, state.xp_level);
                println!("Gamemode: {}", match state.gamemode {
                    0 => "Survival",
                    1 => "Creative",
                    2 => "Adventure",
                    3 => "Spectator",
                    _ => "Unknown"
                });
                println!("");
                println!("=== World Statistics ===");
                println!("Loaded Chunks: {}", world.chunk_count());
                println!("Entities: {}", bot.snapshot().entities.len());
                println!("Players Online: {}", bot.players().len());
                println!("Weather: {}", if state.raining { 
                    if state.thundering { "Thunderstorm" } 
                    else { "Raining" } 
                } else { 
                    "Clear" 
                });
                println!("Time: Day {} ({:02}:{:02})", 
                    state.world_time / 24000,
                    (state.world_time % 24000 / 1000 + 6) % 24,
                    (state.world_time % 1000 * 60 / 1000));
            }
            "compass" => {
                let state = bot.state();
                let yaw = ((state.yaw % 360.0) + 360.0) % 360.0;
                
                let direction = match yaw {
                    0.0..=22.5 | 337.5..=360.0 => "South",
                    22.5..=67.5 => "Southwest",
                    67.5..=112.5 => "West",
                    112.5..=157.5 => "Northwest",
                    157.5..=202.5 => "North",
                    202.5..=247.5 => "Northeast",
                    247.5..=292.5 => "East",
                    292.5..=337.5 => "Southeast",
                    _ => "Unknown"
                };
                
                println!("Facing: {} ({:.1}°)", direction, yaw);
                println!("Pitch: {:.1}°", state.pitch);
            }
            "block" => {
                let state = bot.state();
                let world = bot.world();
                
                // Get block at feet
                let (bx, by, bz) = (
                    state.position.x.floor() as i32,
                    state.position.y.floor() as i32,
                    state.position.z.floor() as i32
                );
                
                let block_state = world.get_block(bx, by, bz);
                if block_state == 0 {
                    println!("Block at feet ({}, {}, {}): Air", bx, by, bz);
                } else {
                    println!("Block at feet ({}, {}, {}):", bx, by, bz);
                    println!("  State ID: {}", block_state);
                }
                
                // Get block at head level
                let head_y = by + 1;
                let head_block = world.get_block(bx, head_y, bz);
                if head_block == 0 {
                    println!("Block at head ({}, {}, {}): Air", bx, head_y, bz);
                } else {
                    println!("Block at head ({}, {}, {}): State {}", bx, head_y, bz, head_block);
                }
            }
            "chunk" => {
                let state = bot.state();
                let world = bot.world();
                
                let (bx, _, bz) = (
                    state.position.x.floor() as i32,
                    state.position.y.floor() as i32,
                    state.position.z.floor() as i32
                );
                let (cx, cz) = (bx >> 4, bz >> 4);
                
                println!("Current Chunk: ({}, {})", cx, cz);
                println!("Chunk Status: {}", 
                    if world.chunk_count() > 0 { "Loaded" } else { "Not loaded" });
                println!("Total Loaded Chunks: {}", world.chunk_count());
                
                // Show some block data from the chunk
                let local_x = ((bx % 16) + 16) % 16;
                let local_z = ((bz % 16) + 16) % 16;
                println!("Position in Chunk: ({}, {})", local_x, local_z);
            }
            cmd if cmd.starts_with("say ") => {
                let message = &cmd[4..];
                bot.say(message);
                println!("Sent: {}", message);
            }
            cmd if cmd.starts_with("/") => {
                let command = &cmd[1..];
                bot.perform(command);
                println!("Sent command: /{}", command);
            }
            "spawn" => {
                let state = bot.state();
                if let Some(spawn) = state.spawn {
                    let dist = state.position.distance_to(spawn);
                    println!("Spawn Point: ({:.1}, {:.1}, {:.1})", spawn.x, spawn.y, spawn.z);
                    println!("Distance: {:.1} blocks", dist);
                    let direction = match (spawn.x - state.position.x, spawn.z - state.position.z) {
                        (dx, dz) if dx.abs() > dz.abs() => if dx > 0.0 { "East" } else { "West" },
                        (dx, dz) if dz.abs() > dx.abs() => if dz > 0.0 { "South" } else { "North" },
                        _ => "Here"
                    };
                    println!("Direction: {}", direction);
                } else {
                    println!("Spawn point not set");
                }
            }
            cmd if cmd.starts_with("tp ") => {
                let parts: Vec<&str> = cmd[3..].split_whitespace().collect();
                if parts.len() == 3 {
                    if let (Ok(x), Ok(y), Ok(z)) = (
                        parts[0].parse::<f64>(),
                        parts[1].parse::<f64>(),
                        parts[2].parse::<f64>()
                    ) {
                        // Use server command for teleportation
                        bot.perform(&format!("tp {} {} {}", x, y, z));
                        println!("Sending teleport command to ({:.1}, {:.1}, {:.1})", x, y, z);
                    } else {
                        println!("usage: tp <x> <y> <z> (numbers only)");
                    }
                } else {
                    println!("usage: tp <x> <y> <z>");
                }
            }
            "clear" => {
                // Clear screen using ANSI escape codes
                print!("\x1B[2J\x1B[1;1H");
            }
            "version" => {
                println!("Menace Minecraft Client");
                println!("Version: 1.20.1 (protocol 763)");
                println!("Built with Rust");
            }
            "light" => {
                let state = bot.state();
                let world = bot.world();
                let (bx, by, bz) = (
                    state.position.x.floor() as i32,
                    state.position.y.floor() as i32,
                    state.position.z.floor() as i32
                );
                
                // Note: Light level calculation would require tracking light data
                // For now, show position info
                println!("Block position: ({}, {}, {})", bx, by, bz);
                println!("Light level tracking not yet implemented");
                println!("Tip: Light levels affect mob spawning and crop growth");
            }
            "summary" => {
                let state = bot.state();
                let world = bot.world();
                
                println!("╔══════════════════════════════════════════╗");
                println!("║         BOT STATUS SUMMARY              ║");
                println!("╠══════════════════════════════════════════╣");
                println!("║ Position: ({:.1}, {:.1}, {:.1})", 
                    state.position.x, state.position.y, state.position.z);
                println!("║ Health: {:.1}/20  Food: {}/20  XP: {}", 
                    state.health, state.food, state.xp_level);
                println!("║ Gamemode: {}", match state.gamemode {
                    0 => "Survival",
                    1 => "Creative",
                    2 => "Adventure",
                    3 => "Spectator",
                    _ => "Unknown"
                });
                println!("║ Weather: {}", if state.raining { 
                    if state.thundering { "Thunderstorm" } 
                    else { "Raining" } 
                } else { 
                    "Clear" 
                });
                println!("║ Chunks: {}  Entities: {}  Players: {}", 
                    world.chunk_count(), 
                    bot.snapshot().entities.len(),
                    bot.players().len());
                println!("╚══════════════════════════════════════════╝");
            }
            "input" => {
                let input = match args.first().copied().unwrap_or("") {
                    "w" => Input::new(1.0, 0.0),
                    "s" => Input::new(-1.0, 0.0),
                    "a" => Input::new(0.0, -1.0),
                    "d" => Input::new(0.0, 1.0),
                    _ => Input::default(),
                };
                bot.set_input(input);
            }
            "jump" => bot.jump(),
            "respawn" => bot.respawn(),
            "container" => {
                if let Some(container) = bot.container() {
                    println!(
                        "{} (window {}, {} slots)",
                        container.title,
                        container.window_id,
                        container.slots.len()
                    );
                    for (i, stack) in container.slots.iter().enumerate() {
                        if !stack.is_empty() {
                            println!("  {i:>2}: item {} x{}", stack.item_id, stack.count);
                        }
                    }
                } else {
                    println!("no container open (right-click one: order a Task::Use first)");
                    for (i, stack) in bot.inventory().iter().enumerate() {
                        if !stack.is_empty() {
                            println!("  inv {i:>2}: item {} x{}", stack.item_id, stack.count);
                        }
                    }
                }
            }
            "click" => {
                let slot: i16 = match args.first().and_then(|s| s.parse().ok()) {
                    Some(slot) => slot,
                    None => {
                        println!("usage: click <slot> [left|right|shift|drop|dropall]");
                        continue;
                    }
                };
                let (window_id, button, mode) = match args.get(1).copied().unwrap_or("left") {
                    "right" => (0, 1, ClickMode::Pickup),
                    "shift" => (0, 0, ClickMode::QuickMove),
                    "drop" => (0, 0, ClickMode::Throw),
                    "dropall" => (0, 1, ClickMode::Throw),
                    _ => (0, 0, ClickMode::Pickup),
                };
                let window_id = match bot.container() {
                    Some(container) => container.window_id,
                    None => window_id,
                };
                bot.click_container(window_id, slot, button, mode);
            }
            "close" => bot.close_container(),
            "cmd" => {
                let command = args.join(" ");
                if command.is_empty() {
                    println!("usage: cmd <server-command> (no leading slash)");
                } else {
                    bot.perform(command);
                }
            }
            "slot" => match number(0) {
                Some(slot) => bot.set_held_slot(slot as i8),
                None => println!("usage: slot <0-8>"),
            },
            "block" => match (number(0), number(1), number(2)) {
                (Some(x), Some(y), Some(z)) => {
                    let world = bot.world();
                    let state_id = world.get_block(x as i32, y as i32, z as i32);
                    let name = menace_world::BlockTable::get().name(state_id);
                    println!("block ({x}, {y}, {z}) = {name} (state {state_id})");
                }
                _ => println!("usage: block <x> <y> <z>"),
            },
            "scan" => {
                let pattern = args.first().copied().unwrap_or("");
                let radius = number(1).unwrap_or(6.0) as i32;
                if pattern.is_empty() {
                    println!("usage: scan <name-substring> [radius]");
                    continue;
                }
                let position = bot.state().position;
                let (px, py, pz) = (position.x as i32, position.y as i32, position.z as i32);
                let world = bot.world();
                let mut hits: Vec<(f64, i32, i32, i32)> = Vec::new();
                for dx in -radius..=radius {
                    for dy in -radius..=radius {
                        for dz in -radius..=radius {
                            let (x, y, z) = (px + dx, py + dy, pz + dz);
                            let state_id = world.get_block(x, y, z);
                            if state_id == 0 {
                                continue;
                            }
                            if menace_world::BlockTable::get()
                                .name(state_id)
                                .contains(pattern)
                            {
                                let dist = ((dx * dx + dz * dz) as f64).sqrt()
                                    + dy.abs() as f64 * 1.5;
                                hits.push((dist, x, y, z));
                            }
                        }
                    }
                }
                hits.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
                println!(
                    "scan \"{pattern}\" r={radius}: {} hits (nearest first)",
                    hits.len()
                );
                for (_, x, y, z) in hits.iter().take(12) {
                    println!("  {x} {y} {z}");
                }
            }
            "use" => {
                bot.use_item(menace_bot::Hand::Main);
            }
            "attack" => match number(0) {
                Some(id) => bot.attack(id as i32),
                None => println!("usage: attack <entity-id>"),
            },
            "inv" => {
                let state = bot.state();
                println!("Inventory:");
                println!("  Armor:");
                for (i, slot_name) in ["Boots", "Leggings", "Chestplate", "Helmet"].iter().enumerate() {
                    let stack = &state.inventory[5 + i];
                    if !stack.is_empty() {
                        println!("    {}: item {} x{}", slot_name, stack.item_id, stack.count);
                    } else {
                        println!("    {}: empty", slot_name);
                    }
                }
                println!("  Hotbar:");
                for i in 0..9 {
                    let stack = &state.hotbar[i];
                    let marker = if i == state.held_slot as usize { " *" } else { "" };
                    if !stack.is_empty() {
                        println!("    [{}]{}: item {} x{}", i, marker, stack.item_id, stack.count);
                    } else {
                        println!("    [{}]{}: empty", i, marker);
                    }
                }
                println!("  Off-hand:");
                let offhand = &state.inventory[45];
                if !offhand.is_empty() {
                    println!("    item {} x{}", offhand.item_id, offhand.count);
                } else {
                    println!("    empty");
                }
                let main_count = state.inventory[9..36].iter().filter(|s| !s.is_empty()).count();
                if main_count > 0 {
                    println!("  Main inventory: {} slots filled", main_count);
                }
            }
            "status" => {
                let state = bot.state();
                println!(
                    "pos ({:.2}, {:.2}, {:.2}) yaw {:.1} pitch {:.1} health {} chunks {} ping {}ms",
                    state.position.x,
                    state.position.y,
                    state.position.z,
                    state.yaw,
                    state.pitch,
                    state.health,
                    bot.world().chunk_count(),
                    bot.latency_ms()
                );
            }
            "players" => {
                let players = bot.players();
                if players.is_empty() {
                    println!("no other players online");
                } else {
                    println!("{} player(s) online:", players.len());
                    for p in players {
                        let gm = match p.gamemode {
                            0 => "survival",
                            1 => "creative",
                            2 => "adventure",
                            3 => "spectator",
                            _ => "unknown",
                        };
                        println!("  {} - {} (ping: {}ms)", p.name, gm, p.latency);
                    }
                }
            }
            "time" => {
                let state = bot.state();
                let time_of_day = state.world_time % 24000;
                let hours = (time_of_day / 1000 + 6) % 24;
                let minutes = ((time_of_day % 1000) * 60 / 1000);
                println!("world time: day {}, {:02}:{:02} ({})", 
                    state.world_age, hours, minutes, time_of_day);
            }
            "pos" => {
                let state = bot.state();
                let (bx, by, bz) = (
                    state.position.x.floor() as i32,
                    state.position.y.floor() as i32,
                    state.position.z.floor() as i32
                );
                let (cx, cz) = (bx >> 4, bz >> 4);
                println!("position: ({:.2}, {:.2}, {:.2})", 
                    state.position.x, state.position.y, state.position.z);
                println!("block: ({}, {}, {})", bx, by, bz);
                println!("chunk: ({}, {})", cx, cz);
                println!("yaw: {:.1}, pitch: {:.1}", state.yaw, state.pitch);
                println!("on_ground: {}", state.on_ground);
            }
            "entities" => {
                let snapshot = bot.snapshot();
                let player_pos = snapshot.player.position;
                let mut entities: Vec<_> = snapshot.entities.values()
                    .filter(|e| e.position.distance_to(player_pos) < 64.0)
                    .collect();
                entities.sort_by(|a, b| {
                    let da = a.position.distance_to(player_pos);
                    let db = b.position.distance_to(player_pos);
                    da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
                });
                if entities.is_empty() {
                    println!("no entities nearby");
                } else {
                    println!("{} entit(y/ies) within 64 blocks:", entities.len());
                    for e in entities.iter().take(20) {
                        let dist = e.position.distance_to(player_pos);
                        println!("  {} ({}) at ({:.1}, {:.1}, {:.1}) - {:.1}m", 
                            e.id, e.kind_name, 
                            e.position.x, e.position.y, e.position.z, dist);
                    }
                    if entities.len() > 20 {
                        println!("  ... and {} more", entities.len() - 20);
                    }
                }
            }
            "velocity" => {
                let state = bot.state();
                let v = state.velocity;
                let speed = (v.x * v.x + v.y * v.y + v.z * v.z).sqrt();
                println!("velocity: ({:.3}, {:.3}, {:.3})", v.x, v.y, v.z);
                println!("speed: {:.3} m/tick ({:.3} m/s)", speed, speed * 20.0);
                println!("sprinting: {}", state.sprinting);
                println!("sneaking: {}", state.sneaking);
                println!("flying: {}", state.flying);
            }
            "look" => {
                let state = bot.state();
                let eye = state.eye();
                let yaw_rad = (state.yaw as f64).to_radians();
                let pitch_rad = (state.pitch as f64).to_radians();
                
                // Calculate look direction
                let dx = -yaw_rad.sin() * pitch_rad.cos();
                let dy = -pitch_rad.sin();
                let dz = yaw_rad.cos() * pitch_rad.cos();
                
                // Raycast up to 6 blocks
                let world = bot.world();
                let mut x = eye.x;
                let mut y = eye.y;
                let mut z = eye.z;
                let step = 0.1;
                let max_dist = 6.0;
                let mut dist = 0.0;
                
                while dist < max_dist {
                    x += dx * step;
                    y += dy * step;
                    z += dz * step;
                    dist += step;
                    
                    let bx = x.floor() as i32;
                    let by = y.floor() as i32;
                    let bz = z.floor() as i32;
                    
                    let block_state = world.get_block(bx, by, bz);
                    if block_state != 0 {
                        println!("Looking at block:");
                        println!("  position: ({}, {}, {})", bx, by, bz);
                        println!("  distance: {:.2} blocks", dist);
                        println!("  state: {}", block_state);
                        return Ok(());
                    }
                }
                println!("Not looking at any block (air for 6+ blocks)");
            }
            "health" => {
                let state = bot.state();
                let hearts = (state.health / 2.0).ceil() as i32;
                let half_hearts = (state.health % 2.0 > 0.5) as i32;
                let food_drums = (state.food / 2) as i32;
                let food_half = (state.food % 2) as i32;
                
                println!("Health: {:.1}/20 ({} hearts{})", state.health, hearts, if half_hearts > 0 { " + half" } else { "" });
                println!("Food: {}/20 ({} drums{})", state.food, food_drums, if food_half > 0 { " + half" } else { "" });
                println!("Saturation: {:.1}", state.saturation);
                println!("XP Level: {}", state.xp_level);
                
                if state.health <= 6.0 {
                    println!("⚠ Low health!");
                }
                if state.food <= 6 {
                    println!("⚠ Low food!");
                }
            }
            "weather" => {
                let state = bot.state();
                let time_of_day = state.world_time % 24000;
                let day = state.world_time / 24000;
                
                // Determine time period
                let period = match time_of_day {
                    0..=5999 => "Morning/Sunrise",
                    6000..=11999 => "Day",
                    12000..=13799 => "Evening/Sunset",
                    13800..=23999 => "Night",
                    _ => "Unknown"
                };
                
                // Calculate hours and minutes
                let hours = (time_of_day / 1000 + 6) % 24;
                let minutes = ((time_of_day % 1000) * 60 / 1000) as i32;
                
                println!("Time: Day {}, {:02}:{:02} ({})", day, hours, minutes, period);
                println!("World Age: {} ticks ({:.1} days)", state.world_time, state.world_time as f64 / 24000.0);
                
                // Weather information
                if state.raining {
                    println!("Weather: Raining (level: {:.0}%)", state.rain_level * 100.0);
                    if state.thundering {
                        println!("  Thunderstorm! (level: {:.0}%)", state.thunder_level * 100.0);
                    }
                } else {
                    println!("Weather: Clear");
                }
            }
            "abilities" => {
                let state = bot.state();
                let gm_name = match state.gamemode {
                    0 => "Survival",
                    1 => "Creative",
                    2 => "Adventure",
                    3 => "Spectator",
                    _ => "Unknown"
                };
                
                println!("Gamemode: {} ({})", state.gamemode, gm_name);
                println!("Can fly: {}", state.gamemode == 1 || state.gamemode == 3);
                println!("Flying: {}", state.flying);
                println!("Invulnerable: {}", state.gamemode == 1 || state.gamemode == 3);
                println!("Can break blocks: {}", state.gamemode != 2);
                println!("Can place blocks: {}", state.gamemode != 2);
            }
            "dimension" => {
                let state = bot.state();
                println!("Dimension: {}", state.dimension);
                println!("Dimension Type: {}", state.dimension_type);
                
                if let Some(spawn) = state.spawn {
                    println!("Spawn Point: ({:.1}, {:.1}, {:.1})", spawn.x, spawn.y, spawn.z);
                } else {
                    println!("Spawn Point: Not set");
                }
                
                // Show view distance
                println!("View Distance: {} chunks", state.view_distance);
            }
            "biome" => {
                let state = bot.state();
                let (bx, by, bz) = (
                    state.position.x.floor() as i32,
                    state.position.y.floor() as i32,
                    state.position.z.floor() as i32
                );
                
                // Note: Biome tracking not yet implemented
                // This would require parsing biome data from chunks
                println!("Biome: Not tracked yet (requires chunk biome data parsing)");
                println!("Position: ({}, {}, {})", bx, by, bz);
            }
            "help" => {
                println!("Available commands:");
                println!("  Movement:");
                println!("    forward, back, left, right, jump, sprint, stop_sprint");
                println!("    look <yaw> <pitch>");
                println!("  Actions:");
                println!("    dig <x> <y> <z>, place <x> <y> <z> <face>");
                println!("    attack <entity_id>, use, respawn");
                println!("    slot <0-8>, swap_hand");
                println!("  Info:");
                println!("    status, pos, players, entities, inv");
                println!("    time, weather, health, dimension, biome");
                println!("    velocity, look, abilities");
                println!("  Other:");
                println!("    stop, quit, exit");
            }
            "stats" => {
                let state = bot.state();
                let world = bot.world();
                
                println!("=== Bot Statistics ===");
                println!("Position: ({:.1}, {:.1}, {:.1})", 
                    state.position.x, state.position.y, state.position.z);
                println!("Health: {:.1}/20, Food: {}/20, XP Level: {}", 
                    state.health, state.food, state.xp_level);
                println!("Gamemode: {}", match state.gamemode {
                    0 => "Survival",
                    1 => "Creative",
                    2 => "Adventure",
                    3 => "Spectator",
                    _ => "Unknown"
                });
                println!("");
                println!("=== World Statistics ===");
                println!("Loaded Chunks: {}", world.chunk_count());
                println!("Entities: {}", bot.snapshot().entities.len());
                println!("Players Online: {}", bot.players().len());
                println!("Weather: {}", if state.raining { 
                    if state.thundering { "Thunderstorm" } 
                    else { "Raining" } 
                } else { 
                    "Clear" 
                });
                println!("Time: Day {} ({:02}:{:02})", 
                    state.world_time / 24000,
                    (state.world_time % 24000 / 1000 + 6) % 24,
                    (state.world_time % 1000 * 60 / 1000));
            }
            "compass" => {
                let state = bot.state();
                let yaw = ((state.yaw % 360.0) + 360.0) % 360.0;
                
                let direction = match yaw {
                    0.0..=22.5 | 337.5..=360.0 => "South",
                    22.5..=67.5 => "Southwest",
                    67.5..=112.5 => "West",
                    112.5..=157.5 => "Northwest",
                    157.5..=202.5 => "North",
                    202.5..=247.5 => "Northeast",
                    247.5..=292.5 => "East",
                    292.5..=337.5 => "Southeast",
                    _ => "Unknown"
                };
                
                println!("Facing: {} ({:.1}°)", direction, yaw);
                println!("Pitch: {:.1}°", state.pitch);
            }
            "block" => {
                let state = bot.state();
                let world = bot.world();
                
                // Get block at feet
                let (bx, by, bz) = (
                    state.position.x.floor() as i32,
                    state.position.y.floor() as i32,
                    state.position.z.floor() as i32
                );
                
                let block_state = world.get_block(bx, by, bz);
                if block_state == 0 {
                    println!("Block at feet ({}, {}, {}): Air", bx, by, bz);
                } else {
                    println!("Block at feet ({}, {}, {}):", bx, by, bz);
                    println!("  State ID: {}", block_state);
                }
                
                // Get block at head level
                let head_y = by + 1;
                let head_block = world.get_block(bx, head_y, bz);
                if head_block == 0 {
                    println!("Block at head ({}, {}, {}): Air", bx, head_y, bz);
                } else {
                    println!("Block at head ({}, {}, {}): State {}", bx, head_y, bz, head_block);
                }
            }
            "chunk" => {
                let state = bot.state();
                let world = bot.world();
                
                let (bx, _, bz) = (
                    state.position.x.floor() as i32,
                    state.position.y.floor() as i32,
                    state.position.z.floor() as i32
                );
                let (cx, cz) = (bx >> 4, bz >> 4);
                
                println!("Current Chunk: ({}, {})", cx, cz);
                println!("Chunk Status: {}", 
                    if world.chunk_count() > 0 { "Loaded" } else { "Not loaded" });
                println!("Total Loaded Chunks: {}", world.chunk_count());
                
                // Show some block data from the chunk
                let local_x = ((bx % 16) + 16) % 16;
                let local_z = ((bz % 16) + 16) % 16;
                println!("Position in Chunk: ({}, {})", local_x, local_z);
            }
            cmd if cmd.starts_with("say ") => {
                let message = &cmd[4..];
                bot.say(message);
                println!("Sent: {}", message);
            }
            cmd if cmd.starts_with("/") => {
                let command = &cmd[1..];
                bot.perform(command);
                println!("Sent command: /{}", command);
            }
            "spawn" => {
                let state = bot.state();
                if let Some(spawn) = state.spawn {
                    let dist = state.position.distance_to(spawn);
                    println!("Spawn Point: ({:.1}, {:.1}, {:.1})", spawn.x, spawn.y, spawn.z);
                    println!("Distance: {:.1} blocks", dist);
                    let direction = match (spawn.x - state.position.x, spawn.z - state.position.z) {
                        (dx, dz) if dx.abs() > dz.abs() => if dx > 0.0 { "East" } else { "West" },
                        (dx, dz) if dz.abs() > dx.abs() => if dz > 0.0 { "South" } else { "North" },
                        _ => "Here"
                    };
                    println!("Direction: {}", direction);
                } else {
                    println!("Spawn point not set");
                }
            }
            cmd if cmd.starts_with("tp ") => {
                let parts: Vec<&str> = cmd[3..].split_whitespace().collect();
                if parts.len() == 3 {
                    if let (Ok(x), Ok(y), Ok(z)) = (
                        parts[0].parse::<f64>(),
                        parts[1].parse::<f64>(),
                        parts[2].parse::<f64>()
                    ) {
                        // Use server command for teleportation
                        bot.perform(&format!("tp {} {} {}", x, y, z));
                        println!("Sending teleport command to ({:.1}, {:.1}, {:.1})", x, y, z);
                    } else {
                        println!("usage: tp <x> <y> <z> (numbers only)");
                    }
                } else {
                    println!("usage: tp <x> <y> <z>");
                }
            }
            "stop" | "quit" | "exit" => {
                bot.disconnect();
                return Ok(());
            }
            other => println!("unknown command: {other} (try 'help')"),
        }
        // let the loop pick the command up
        std::thread::sleep(Duration::from_millis(50));
    }
}
