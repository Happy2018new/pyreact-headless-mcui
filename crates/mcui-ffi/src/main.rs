//! `mcui-cli`: Quick headless rendering & anti-blindspot diff CLI.
//!
//! Usage:
//!   mcui-cli render <screen_def> <out.png> [--width 1280] [--height 720] [--scale 3]
//!            [--game-data <dir>] [--pack <dir>]... [--touch] [--placeholders]
//!   mcui-cli diff <actual.png> <ref.png> [--montage <out.png>] [--threshold 2] [--max-clusters 6]
//!   mcui-cli version

use std::env;
use std::process;

use mcui_core::{EngineConfig, UiEngine};
use mcui_render::{compute_diff, render_diff_montage, DiffConfig, Framebuffer};

fn print_usage() {
    eprintln!(
        "mcui-cli {}\n\
         Usage:\n\
           mcui-cli render <screen_def> <out.png> [--width 1280] [--height 720] [--scale 3] [--game-data <dir>] [--pack <dir>]... [--touch] [--placeholders]\n\
           mcui-cli diff <actual.png> <ref.png> [--montage <out.png>] [--threshold 2] [--max-clusters 6]\n\
           mcui-cli version",
        env!("CARGO_PKG_VERSION")
    );
}

fn cmd_render(args: &[String]) -> Result<(), String> {
    if args.len() < 2 {
        return Err("render requires <screen_def> <out.png>".to_string());
    }
    let screen_def = &args[0];
    let out_png = &args[1];
    let mut cfg = EngineConfig::default();
    let mut draw_placeholders = false;

    let mut i = 2usize;
    while i < args.len() {
        match args[i].as_str() {
            "--width" if i + 1 < args.len() => {
                cfg.phys_width = args[i + 1]
                    .parse()
                    .map_err(|e| format!("invalid --width: {}", e))?;
                i += 2;
            }
            "--height" if i + 1 < args.len() => {
                cfg.phys_height = args[i + 1]
                    .parse()
                    .map_err(|e| format!("invalid --height: {}", e))?;
                i += 2;
            }
            "--scale" if i + 1 < args.len() => {
                cfg.gui_scale = Some(
                    args[i + 1]
                        .parse()
                        .map_err(|e| format!("invalid --scale: {}", e))?,
                );
                i += 2;
            }
            "--game-data" if i + 1 < args.len() => {
                cfg.game_data_root = Some(args[i + 1].clone());
                i += 2;
            }
            "--pack" if i + 1 < args.len() => {
                cfg.extra_packs.push(args[i + 1].clone());
                i += 2;
            }
            "--locale" if i + 1 < args.len() => {
                cfg.locale = args[i + 1].clone();
                i += 2;
            }
            "--touch" => {
                cfg.touch_mode = true;
                i += 1;
            }
            "--placeholders" => {
                draw_placeholders = true;
                i += 1;
            }
            other => return Err(format!("unknown option: {}", other)),
        }
    }

    let mut engine = UiEngine::new(cfg).map_err(|e| e.to_string())?;
    engine
        .create_screen("cli_main", screen_def, false, true, None)
        .map_err(|e| e.to_string())?;
    let info = engine
        .render_png(out_png, draw_placeholders, [0, 0, 0, 255])
        .map_err(|e| e.to_string())?;
    println!("{}", serde_json::to_string_pretty(&info).unwrap());
    Ok(())
}

fn cmd_diff(args: &[String]) -> Result<(), String> {
    if args.len() < 2 {
        return Err("diff requires <actual.png> <ref.png>".to_string());
    }
    let actual_path = &args[0];
    let ref_path = &args[1];
    let mut montage_out: Option<String> = None;
    let mut cfg = DiffConfig::default();

    let mut i = 2usize;
    while i < args.len() {
        match args[i].as_str() {
            "--montage" if i + 1 < args.len() => {
                montage_out = Some(args[i + 1].clone());
                i += 2;
            }
            "--threshold" if i + 1 < args.len() => {
                cfg.channel_threshold = args[i + 1]
                    .parse()
                    .map_err(|e| format!("invalid --threshold: {}", e))?;
                i += 2;
            }
            "--max-clusters" if i + 1 < args.len() => {
                let mc: usize = args[i + 1]
                    .parse()
                    .map_err(|e| format!("invalid --max-clusters: {}", e))?;
                cfg.max_clusters = mc;
                cfg.montage_top_k = mc;
                i += 2;
            }
            other => return Err(format!("unknown option: {}", other)),
        }
    }

    let actual_fb = Framebuffer::load_png(actual_path).map_err(|e| e.to_string())?;
    let ref_fb = Framebuffer::load_png(ref_path).map_err(|e| e.to_string())?;
    let report = compute_diff(&actual_fb, &ref_fb, &[], &[], &cfg).map_err(|e| e.to_string())?;
    if let Some(ref mpath) = montage_out {
        let montage =
            render_diff_montage(&actual_fb, &ref_fb, &report, &cfg).map_err(|e| e.to_string())?;
        montage.save_png(mpath).map_err(|e| e.to_string())?;
    }
    println!("{}", serde_json::to_string_pretty(&report).unwrap());
    Ok(())
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.is_empty() {
        print_usage();
        return;
    }
    let result = match args[0].as_str() {
        "version" | "--version" | "-V" => {
            println!("mcui-cli {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        "render" => cmd_render(&args[1..]),
        "diff" => cmd_diff(&args[1..]),
        "help" | "--help" | "-h" => {
            print_usage();
            Ok(())
        }
        other => Err(format!("unknown subcommand: {}", other)),
    };
    if let Err(err) = result {
        eprintln!("error: {}", err);
        print_usage();
        process::exit(1);
    }
}
