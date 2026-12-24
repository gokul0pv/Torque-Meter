//! Smart Torque Meter — check station for Kilews KTM torque meters (KTM-150 on a USB/FTDI COM port).
//!
//!   SmartTorqueMeter.exe           the window
//!   SmartTorqueMeter.exe --demo    with the demo meter (no hardware) for this launch
//!
//! Environment: SMART_TORQUE_HOME moves the settings file and default folders (tests, training PCs).

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod charts;
mod config;
mod cycle;
mod frame;
mod gui;
mod history;
mod meter;
mod prog_forms;
mod programs;
mod screens;
mod shift;
mod sn;
mod units;
mod xmlout;

const HELP: &str = "Smart Torque Meter (by Gokul PV)

Usage: SmartTorqueMeter [--demo]

  --demo   use the demo meter (no hardware) for this launch";

fn main() {
    let mut demo = false;
    for a in std::env::args().skip(1) {
        match a.as_str() {
            "--demo" => demo = true,
            "--help" | "-h" | "/?" => {
                println!("{}", HELP);
                return;
            }
            other => {
                gui::message_box("Smart Torque Meter", &format!("Unknown option {}\n\n{}", other, HELP));
                std::process::exit(2);
            }
        }
    }
    if let Err(e) = gui::run(demo) {
        gui::message_box("Smart Torque Meter", &format!("The window could not start:\n{}", e));
        std::process::exit(1);
    }
}
