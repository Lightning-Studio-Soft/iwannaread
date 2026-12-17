//! `iwr-novel`: a short visual novel used as an iwannaread test target.
//! Controls, flags and the log format: the `iwr_minigames` crate docs.

use iwr_minigames::common::{self, CommonArgs};
use iwr_minigames::novel::{self, Config, Novel};

const USAGE: &str = "iwr-novel [--autoplay] [--tour] [--speed X] [--seed N] [--cps N] [--auto-delay MS] \
[--quit-at-end] [--hold MS] [--log FILE] [--truth FILE] [--size WxH] [--position X,Y] [--fullscreen] [--title T] [--font FILE]... [--font-family NAME]";

fn main() -> iced::Result {
    let mut cfg = Config::default();
    let parsed = CommonArgs::parse("iwr-novel", std::env::args().skip(1), |flag, it| {
        let mut num = |name: &str| -> Result<f64, String> {
            it.next()
                .and_then(|v| v.parse().ok())
                .ok_or_else(|| format!("{name} needs a number"))
        };
        match flag {
            "--cps" => cfg.cps = num(flag)?,
            "--auto-delay" => cfg.auto_delay_ms = num(flag)?,
            "--tour" => cfg.tour = true,
            _ => return Ok(false),
        }
        Ok(true)
    });
    let args = match parsed {
        Ok(a) => a,
        Err(e) => {
            if e != "help" {
                eprintln!("iwr-novel: {e}");
            }
            eprintln!("usage: {USAGE}");
            std::process::exit(2);
        }
    };
    if let Some(path) = &args.truth {
        if let Err(e) = common::write_truth(path, &novel::truth()) {
            eprintln!("iwr-novel: {path}: {e}");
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
            eprintln!("iwr-novel: {e}");
            std::process::exit(2);
        }
    };
    let log = match args.log.as_deref().map(std::fs::File::create).transpose() {
        Ok(l) => l,
        Err(e) => {
            eprintln!("iwr-novel: --log: {e}");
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
                Novel::new(cfg.clone(), log).with_size(size),
                iced::Task::none(),
            )
        },
        Novel::update,
        Novel::view,
        Novel::subscription
    )
}
