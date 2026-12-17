//! `iwr-rhythm`: a rhythm game used as an iwannaread test target.
//! Controls, flags and the log format: the `iwr_minigames` crate docs.

use iwr_minigames::common::{self, CommonArgs};
use iwr_minigames::rhythm::{self, Config, Rhythm};

const USAGE: &str = "iwr-rhythm [--autoplay] [--speed X] [--seed N] [--song 0|1|2] [--difficulty 0|1|2] \
[--quit-at-end] [--hold MS] [--log FILE] [--truth FILE] [--size WxH] [--position X,Y] [--fullscreen] [--title T] [--font FILE]... [--font-family NAME]";

fn main() -> iced::Result {
    let mut cfg = Config::default();
    let parsed = CommonArgs::parse("iwr-rhythm", std::env::args().skip(1), |flag, it| {
        let mut idx = |name: &str| -> Result<usize, String> {
            it.next()
                .and_then(|v| v.parse().ok())
                .filter(|v: &usize| *v <= 2)
                .ok_or_else(|| format!("{name} is 0, 1 or 2"))
        };
        match flag {
            "--song" => cfg.song = idx(flag)?,
            "--difficulty" => cfg.difficulty = idx(flag)?,
            _ => return Ok(false),
        }
        Ok(true)
    });
    let args = match parsed {
        Ok(a) => a,
        Err(e) => {
            if e != "help" {
                eprintln!("iwr-rhythm: {e}");
            }
            eprintln!("usage: {USAGE}");
            std::process::exit(2);
        }
    };
    if let Some(path) = &args.truth {
        if let Err(e) = common::write_truth(path, &rhythm::truth()) {
            eprintln!("iwr-rhythm: {path}: {e}");
            std::process::exit(1);
        }
        return Ok(());
    }
    cfg.autoplay = args.autoplay;
    cfg.speed = args.speed;
    cfg.seed = args.seed;
    cfg.quit_at_end = args.quit_at_end;
    cfg.hold_ms = args.hold_ms;
    let (fonts, family) = match common::resolve_fonts(&args) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("iwr-rhythm: {e}");
            std::process::exit(2);
        }
    };
    let log = match args.log.as_deref().map(std::fs::File::create).transpose() {
        Ok(l) => l,
        Err(e) => {
            eprintln!("iwr-rhythm: --log: {e}");
            std::process::exit(2);
        }
    };
    let size = iced::Size::new(args.size.0, args.size.1);
    iwr_minigames::launch!(
        args,
        fonts,
        family,
        move || {
            let log = log.as_ref().and_then(|f| f.try_clone().ok());
            (
                Rhythm::new(cfg.clone(), log).with_size(size),
                iced::Task::none(),
            )
        },
        Rhythm::update,
        Rhythm::view,
        Rhythm::subscription
    )
}
