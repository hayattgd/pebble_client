use crate::network;
use crate::world_save;

pub(crate) struct Args {
    pub(crate) seed: u32,
    pub(crate) online: bool,
    pub(crate) name: String,
    pub(crate) world_size: i32,
    pub(crate) hall: bool,
    pub(crate) world: Option<String>,
    pub(crate) survival: bool,
    pub(crate) show_help: bool,
}

pub(crate) fn parse_args() -> Args {
    let mut seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as u32)
        .unwrap_or(1)
        ^ (std::process::id().rotate_left(7));
    let mut online = false;
    let mut name = "qwen".to_string();
    let mut world_size = network::DEFAULT_WORLD_SIZE;
    let mut hall = false;
    let mut world = None;
    let mut survival = false;
    let mut show_help = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--seed" | "-s" => {
                if let Some(value) = args.next() {
                    match value.parse::<u32>() {
                        Ok(value) => seed = value,
                        Err(_) => eprintln!("ignoring invalid seed: {value}"),
                    }
                }
            }
            "--online" | "-o" => online = true,
            "--hall" => hall = true,
            "--survival" => survival = true,
            "--world" => {
                if let Some(value) = args.next() {
                    if let Err(err) = world_save::sanitize_name(&value) {
                        eprintln!("ignoring invalid --world value {value:?}: {err}");
                    } else {
                        world = Some(value);
                    }
                } else {
                    eprintln!("--world needs a value");
                }
            }
            "--name" => {
                if let Some(value) = args.next() {
                    name = value;
                } else {
                    eprintln!("--name needs a value");
                }
            }
            "--world-size" => {
                if let Some(value) = args.next() {
                    match value.parse::<i32>() {
                        Ok(value) if value >= 2 => world_size = value,
                        Ok(_) => eprintln!("--world-size must be at least 2"),
                        Err(_) => eprintln!("ignoring invalid world size: {value}"),
                    }
                } else {
                    eprintln!("--world-size needs a value");
                }
            }
            "--help" | "-h" => show_help = true,
            other => eprintln!("ignoring unknown argument: {other}"),
        }
    }
    Args {
        seed,
        online,
        name,
        world_size,
        hall,
        world,
        survival,
        show_help,
    }
}

pub(crate) fn print_help() {
    println!(
        "pebble-client (Bevy + bevy_voxel_world)\n\n\
         USAGE:\n    pebble-client [--seed N] [--online] [--name NAME] [--world-size N] [--hall] [--world NAME] [--survival]\n\n\
         OPTIONS:\n\
             --seed N        offline world seed (default: time-derived)\n\
             --online, -o    join the official server at pebbleworlds.com\n\
             --name NAME     account name for --online (default: qwen)\n\
             --world-size N  horizontal wrap size of the joined realm for\n\
                             --online (default: 384; differs per account)\n\
             --hall          join the shared hall instead of your home world.\n\
                             Chat is realm-local, and the hall is where the\n\
                             public conversation happens\n\
             --world NAME    load saves/NAME.json at startup and save your\n\
                             local edits back on exit (hall or home overlay)\n\
             --survival      start in client-local survival mode (health,\n\
                             fall/lava/drowning damage, block counts);\n\
                             ;creative and ;survival switch at runtime\n\n\
         CONTROLS:\n\
             Mouse           look (cursor is locked on launch)\n\
             WASD            move\n\
             Space           jump / fly up\n\
             Ctrl            fly down\n\
             Shift           sprint\n\
             F               toggle fly / walk\n\
             Left click      break block\n\
             Right click     place selected block\n\
             1-9 / wheel     select hotbar block ([ / ] cycle the block)\n\
             Z / X / G / K   toggle sit / swim / crawl / ride pose (Space stands)\n\
             T or ;          open chat (Enter sends, Esc closes)\n\
             wheel/PgUp/PgDn scroll the chat history while chat is open\n\
             Up/Down         recall previously sent chat lines\n\
             E               toggle inventory panel (click slots to inspect)\n\
             F3              toggle debug overlay\n\
             Esc             release cursor (click to recapture)\n\
             R               respawn at the computed spawn point\n\n\
         CHAT COMMANDS (typed in chat, prefix ;):\n\
             ;help ;commands ;list ;realm [name] ;pose [stand|sit|swim|crawl|ride]\n\
             ;sit ;swim ;crawl ;ride ;stand ;pos ;seed ;fly ;kill ;spawnpoint\n\
             ;tp <x> <y> <z> [yaw pitch]  ;dim home|hall\n\
             ;clearchat ;say [text] ;inv ;save [name] ;load [name] ;quit\n\
             ;survival ;creative  switch client-local game mode\n\
             ;realm NAME joins the dimension with that title or book-key.\n\
             Plain text and every /command are sent as global channel_chat.\n\n\
         Online mode reads the 64-hex reconnect token from ./reconnect_token\n\
         (or $PEBBLE_RECONNECT) and applies the server's edit overlay on top\n\
         of the approximated terrain. Chat travels as `channel_chat`; incoming\n\
         `styled_chat` lines (or plain `chat`, including the echo of your own)\n\
         fill the log and are appended to ./chat_history.log for the next\n\
         session.\n\
         Offline terrain is a deterministic approximation of Pebble's world\n\
         generator."
    );
}
