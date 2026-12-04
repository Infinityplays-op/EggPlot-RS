<img width="1846" height="964" alt="2026-12-03_19-13" src="https://github.com/user-attachments/assets/ffdb1857-ac0c-4e3d-b681-9e15b681c1c2" />
<img width="1203" height="817" alt="2026-12-03_19-12" src="https://github.com/user-attachments/assets/1943f707-9f63-4f11-8b40-0949ac2d43bc" />


# EggPlot .RS

A native desktop application written in Rust for controlling **EiBotBoard (EBB)**-based spherical and egg plotters (such as the EggBot). Built with `egui` and `eframe`, it provides an interactive canvas to position, scale, preview, and plot multi-layer SVG artwork onto eggs and Christmas ornaments.

## Features

* **Direct EBB Hardware Control:** Connect via serial port, check firmware status, manually jog the pen and egg motors, release motors, and calibrate pen-up/pen-down servo positions with live feedback.
* **Multi-Layer Color Plotting:** Import multiple SVG files as distinct color layers. The plotter automatically pauses between layers and prompts you to swap pens before resuming.
* **Interactive Canvas & 3D Sphere Preview:** Drag to position layers, scroll to scale, pan/zoom the workspace, visualize pen-up travel moves, and toggle a **3D Ornament Sphere Preview** to see how your artwork wraps around a globe.
* **Ornament & Egg Modes:** Switch between standard Egg Mode (`3200 × 800` steps) and Ornament/Sphere Mode (`3200 × 1000` steps), with options to auto-fit SVGs or mirror X/Y output.
* **Path Optimization & Hatch Fill:** Automatically optimize drawing path order to minimize travel time and generate customizable hatch fills for closed SVG shapes.
* **Real-Time Plot Monitoring:** Track active layer progress, view completed vs. upcoming paths live on the canvas, and pause, resume, or cancel jobs mid-plot.
* **Persistent Settings:** Automatically saves your serial port, servo calibration, speed settings, and workspace preferences between sessions.

## Prerequisites

* **Rust & Cargo:** Install via [rustup.rs](https://rustup.rs) (Edition 2021 or newer).
* **Linux Users (Serial Port Access):** Ensure your user has permission to access serial ports (usually by adding your user to the `dialout` or `uucp` group) and that `libudev` development headers are installed (e.g., `sudo apt install libudev-dev pkg-config` on Debian/Ubuntu).

## Installation & Running

1. **Clone the repository:**
   ```bash
   git clone https://github.com
   cd Egg_Plot_RS
   ```

2. **Build and run in release mode:**
   ```bash
   cargo run --release
   ```

   *(Optional)* To build a standalone executable without running it immediately:
   ```bash
   cargo build --release
   ```
   The compiled binary will be located at `./target/release/Egg_Plot_RS` (or `Egg_Plot_RS.exe` on Windows).

## Canvas Controls

| Action | Control |
| :--- | :--- |
| **Move Selected Layer** | Left-click + Drag |
| **Scale Selected Layer** | Mouse Scroll Wheel |
| **Zoom Workspace View** | `Ctrl` + Mouse Scroll Wheel |
| **Pan Workspace View** | Middle-click + Drag (or `Shift` + Left-click + Drag) |

## Built With

* [`eframe` / `egui`](https://github.com) — Immediate-mode GUI framework
* [`usvg`](https://github.com) & [`kurbo`](https://github.com) — SVG parsing and 2D curve geometry
* [`serialport`](https://github.com) — Cross-platform serial communication with EBB hardware
* [`rfd`](https://github.com) — Native file dialogs
* [`crossbeam-channel`](https://github.com) — Lock-free background worker communication
* [`serde` & `serde_json`](https://github.com) — Configuration serialization

## License

This project is licensed under the **GNU General Public License v3.0** — see the [LICENSE](LICENSE) file for details.

