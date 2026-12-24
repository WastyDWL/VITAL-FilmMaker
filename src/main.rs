#![windows_subsystem = "windows"]
use vital_filmmaker::asset::{Catalog, GameRoot, Kind};
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let scan = args.iter().any(|a| a == "--scan");
    let game = if let Some(i) = args.iter().position(|a| a == "--game") {
        args.get(i + 1)
            .map(|p| GameRoot::validate(p))
            .unwrap_or_else(GameRoot::detect)
    } else if scan {
        GameRoot::detect()
    } else {
        let Some(g) = startup::resolve(args.iter().any(|a| a == "--choose-game")) else {
            return;
        };
        Ok(g)
    };
    if args.iter().any(|a| a == "--scan") {
        match game.and_then(|g| Catalog::load(&g).map(|c| (g, c))) {
            Ok((g, c)) => {
                let s = serde_json::json!({"game":g.0,"counts":Kind::ALL.iter().map(|k|(k.label(),c.count(*k))).collect::<std::collections::BTreeMap<_,_>>(),"warnings":c.warnings});
                println!("{}", serde_json::to_string_pretty(&s).unwrap())
            }
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(1)
            }
        }
        return;
    }
    ui::run(game);
}
mod ui;

mod startup;
