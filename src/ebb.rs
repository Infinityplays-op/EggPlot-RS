use crate::svg_loader::Polyline;
use crossbeam_channel::{unbounded, Receiver, Sender};
use std::io::{BufRead, BufReader, Write};
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub struct PlotLayer {
    pub name: String,
    pub polylines: Vec<Polyline>,
}

#[derive(Clone, Debug)]
pub struct PlotConfig {
    pub layers: Vec<PlotLayer>,
    pub doc_width: f64,
    pub doc_height: f64,
    pub fit_to_egg: bool,
    pub art_scale: f64,
    pub art_offset_egg: f64,
    pub art_offset_pen: f64,
    pub pen_up_pos: u16,
    pub pen_down_pos: u16,
    pub pen_delay_ms: u16,
    pub draw_speed_steps_per_sec: f64,
    pub travel_speed_steps_per_sec: f64,
}

pub enum EbbCommand {
    Connect(String),
    Disconnect,
    PenUp {
        pos: u16,
        delay_ms: u16,
    },
    PenDown {
        pos: u16,
        delay_ms: u16,
    },
    Jog {
        pen_steps: i32,
        egg_steps: i32,
        duration_ms: u32,
    },
    SetHome,
    GoHome {
        pen_up_pos: u16,
        delay_ms: u16,
        speed: f64,
    },
    DisableMotors,
    StartPlot(PlotConfig),
    TogglePause,
    CancelPlot,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PlotState {
    Idle,
    Plotting,
    Paused,
    PenSwap,
}

#[derive(Clone, Debug)]
pub struct EbbStatus {
    pub connected_port: Option<String>,
    pub firmware: String,
    pub last_error: Option<String>,
    pub plot_state: PlotState,
    pub current_path: usize,
    pub total_paths: usize,
    pub current_layer: usize,
    pub total_layers: usize,
    pub active_layer_name: String,
    pub pos_pen: i32,
    pub pos_egg: i32,
}

impl Default for EbbStatus {
    fn default() -> Self {
        Self {
            connected_port: None,
            firmware: "Not connected".into(),
            last_error: None,
            plot_state: PlotState::Idle,
            current_path: 0,
            total_paths: 0,
            current_layer: 0,
            total_layers: 0,
            active_layer_name: String::new(),
            pos_pen: 0,
            pos_egg: 0,
        }
    }
}

pub struct EbbHandle {
    pub cmd_tx: Sender<EbbCommand>,
    pub status_rx: Receiver<EbbStatus>,
}

pub fn list_serial_ports() -> Vec<String> {
    serialport::available_ports()
        .unwrap_or_default()
        .into_iter()
        .map(|p| p.port_name)
        .collect()
}

pub fn spawn_ebb_worker() -> EbbHandle {
    let (cmd_tx, cmd_rx) = unbounded::<EbbCommand>();
    let (status_tx, status_rx) = unbounded::<EbbStatus>();

    std::thread::spawn(move || {
        let mut port: Option<Box<dyn serialport::SerialPort>> = None;
        let mut status = EbbStatus::default();

        while let Ok(cmd) = cmd_rx.recv() {
            match cmd {
                EbbCommand::Connect(port_name) => {
                    match serialport::new(&port_name, 115_200)
                        .timeout(Duration::from_millis(500))
                        .open()
                    {
                        Ok(mut p) => match send_raw(&mut p, "V\r") {
                            Ok(resp) => {
                                status = EbbStatus {
                                    connected_port: Some(port_name),
                                    firmware: resp.trim().to_string(),
                                    ..Default::default()
                                };
                                port = Some(p);
                            }
                            Err(e) => {
                                status.last_error = Some(format!("No EBB response: {e}"));
                            }
                        },
                        Err(e) => {
                            status.last_error = Some(format!("Open failed: {e}"));
                        }
                    }
                }

                EbbCommand::Disconnect => {
                    if let Some(mut p) = port.take() {
                        let _ = send_raw(&mut p, "EM,0,0\r");
                    }
                    status = EbbStatus::default();
                }

                EbbCommand::PenUp { pos, delay_ms } => {
                    if let Some(p) = port.as_mut() {
                        let res = send_raw(p, &format!("SC,4,{pos}\r"))
                            .and_then(|_| send_raw(p, &format!("SP,1,{delay_ms}\r")));
                        if let Err(e) = res {
                            status.last_error = Some(e);
                        }
                    }
                }

                EbbCommand::PenDown { pos, delay_ms } => {
                    if let Some(p) = port.as_mut() {
                        let res = send_raw(p, &format!("SC,5,{pos}\r"))
                            .and_then(|_| send_raw(p, &format!("SP,0,{delay_ms}\r")));
                        if let Err(e) = res {
                            status.last_error = Some(e);
                        }
                    }
                }

                EbbCommand::Jog {
                    pen_steps,
                    egg_steps,
                    duration_ms,
                } => {
                    if let Some(p) = port.as_mut() {
                        let res = send_raw(p, "EM,1,1\r").and_then(|_| {
                            send_raw(p, &format!("SM,{duration_ms},{pen_steps},{egg_steps}\r"))
                        });
                        match res {
                            Ok(_) => {
                                status.pos_pen += pen_steps;
                                status.pos_egg += egg_steps;
                            }
                            Err(e) => status.last_error = Some(e),
                        }
                    }
                }

                EbbCommand::SetHome => {
                    status.pos_pen = 0;
                    status.pos_egg = 0;
                }

                EbbCommand::GoHome {
                    pen_up_pos,
                    delay_ms,
                    speed,
                } => {
                    if let Some(p) = port.as_mut() {
                        let _ = send_raw(p, &format!("SC,4,{pen_up_pos}\r"));
                        let _ = send_raw(p, &format!("SP,1,{delay_ms}\r"));
                        std::thread::sleep(Duration::from_millis(delay_ms as u64 + 80));

                        if status.pos_pen != 0 || status.pos_egg != 0 {
                            let mut queue_end = Instant::now();
                            let mut ignore_cancel = false;
                            let _ = execute_move(
                                p,
                                -status.pos_pen,
                                -status.pos_egg,
                                speed,
                                &mut queue_end,
                                &cmd_rx,
                                &status_tx,
                                &mut status,
                                &mut ignore_cancel,
                            );
                            wait_for_queue(&mut queue_end);
                            status.pos_pen = 0;
                            status.pos_egg = 0;
                        }
                    }
                }

                EbbCommand::DisableMotors => {
                    if let Some(p) = port.as_mut() {
                        if let Err(e) = send_raw(p, "EM,0,0\r") {
                            status.last_error = Some(e);
                        } else {
                            status.pos_pen = 0;
                            status.pos_egg = 0;
                        }
                    }
                }

                EbbCommand::StartPlot(cfg) => {
                    if let Some(p) = port.as_mut() {
                        run_plot_job(p, cfg, &cmd_rx, &status_tx, &mut status);
                    }
                }

                EbbCommand::TogglePause | EbbCommand::CancelPlot => {}
            }

            let _ = status_tx.send(status.clone());
        }
    });

    EbbHandle { cmd_tx, status_rx }
}

fn run_plot_job(
    port: &mut Box<dyn serialport::SerialPort>,
    cfg: PlotConfig,
    cmd_rx: &Receiver<EbbCommand>,
    status_tx: &Sender<EbbStatus>,
    status: &mut EbbStatus,
) {
    let total_paths: usize = cfg.layers.iter().map(|l| l.polylines.len()).sum();
    status.plot_state = PlotState::Plotting;
    status.total_paths = total_paths;
    status.current_path = 0;
    status.total_layers = cfg.layers.len();
    status.current_layer = 0;
    status.active_layer_name.clear();
    status.last_error = None;
    let _ = status_tx.send(status.clone());

    let lift_sweep = ((cfg.pen_delay_ms as f32) * 0.75).round() as u16;
    let init_res = send_raw(port, &format!("SC,4,{}\r", cfg.pen_up_pos))
        .and_then(|_| send_raw(port, &format!("SC,5,{}\r", cfg.pen_down_pos)))
        .and_then(|_| send_raw(port, &format!("SP,1,{lift_sweep}\r")))
        .and_then(|_| send_raw(port, "EM,1,1\r"));

    if let Err(e) = init_res {
        status.last_error = Some(e);
        status.plot_state = PlotState::Idle;
        return;
    }
    std::thread::sleep(Duration::from_millis(cfg.pen_delay_ms as u64 + 80));

    let mut queue_end = Instant::now();

    // Auto-home to (0, 0) before starting the plot
    if status.pos_pen != 0 || status.pos_egg != 0 {
        let mut canceled_home = false;
        if let Err(e) = execute_move(
            port,
            -status.pos_pen,
            -status.pos_egg,
            cfg.travel_speed_steps_per_sec,
            &mut queue_end,
            cmd_rx,
            status_tx,
            status,
            &mut canceled_home,
        ) {
            status.last_error = Some(e);
            status.plot_state = PlotState::Idle;
            return;
        }
        wait_for_queue(&mut queue_end);
        status.pos_pen = 0;
        status.pos_egg = 0;
        if canceled_home {
            status.plot_state = PlotState::Idle;
            return;
        }
    }

    let (egg_max_x, egg_max_y) = (3200.0, cfg.doc_height);
    let base_scale = if cfg.fit_to_egg {
        (egg_max_x / cfg.doc_width).min(egg_max_y / cfg.doc_height)
    } else {
        1.0
    };
    let final_scale = base_scale * cfg.art_scale;
    let half_w = (cfg.doc_width * final_scale) * 0.5;
    let half_h = (cfg.doc_height * final_scale) * 0.5;
    let to_steps = |pt: kurbo::Point| -> (i32, i32) {
        let sx = (pt.x * final_scale - half_w + cfg.art_offset_egg).round() as i32;
        let sy = (pt.y * final_scale - half_h + cfg.art_offset_pen).round() as i32;
        (sx, sy)
    };
    let mut cur_egg: i32 = 0;
    let mut cur_pen: i32 = 0;
    let mut pen_is_down = false;
    let mut canceled = false;
    let min_lift_dist_sq: i32 = 15 * 15;
    'outer_layers: for (layer_idx, layer) in cfg.layers.iter().enumerate() {
        status.current_layer = layer_idx + 1;
        status.active_layer_name = layer.name.clone();
        let _ = status_tx.send(status.clone());
        // Between layers (layer_idx > 0), lift pen, return to (0, 0), and pause for pen swap!
        if layer_idx > 0 {
            wait_for_queue(&mut queue_end);
            if pen_is_down {
                let _ = send_raw(port, &format!("SP,1,{lift_sweep}\r"));
                std::thread::sleep(Duration::from_millis(cfg.pen_delay_ms as u64 + 80));
                queue_end = Instant::now();
                pen_is_down = false;
            }
            if cur_egg != 0 || cur_pen != 0 {
                let _ = execute_move(
                    port,
                    -cur_pen,
                    -cur_egg,
                    cfg.travel_speed_steps_per_sec,
                    &mut queue_end,
                    cmd_rx,
                    status_tx,
                    status,
                    &mut canceled,
                );
                wait_for_queue(&mut queue_end);
                cur_egg = 0;
                cur_pen = 0;
                status.pos_egg = 0;
                status.pos_pen = 0;
            }
            if canceled {
                break 'outer_layers;
            }
            status.plot_state = PlotState::PenSwap;
            let _ = status_tx.send(status.clone());
            // Wait until user clicks Resume (or Cancel) after swapping pens
            loop {
                match cmd_rx.recv() {
                    Ok(EbbCommand::TogglePause) => {
                        status.plot_state = PlotState::Plotting;
                        let _ = status_tx.send(status.clone());
                        queue_end = Instant::now();
                        break;
                    }
                    Ok(EbbCommand::CancelPlot) | Err(_) => {
                        canceled = true;
                        break 'outer_layers;
                    }
                    Ok(EbbCommand::PenUp { pos, delay_ms }) => {
                        let _ = send_raw(port, &format!("SC,4,{pos}\r"));
                        let _ = send_raw(port, &format!("SP,1,{delay_ms}\r"));
                    }
                    Ok(EbbCommand::PenDown { pos, delay_ms }) => {
                        let _ = send_raw(port, &format!("SC,5,{pos}\r"));
                        let _ = send_raw(port, &format!("SP,0,{delay_ms}\r"));
                    }
                    _ => {}
                }
            }
            // Ensure pen is raised and calibrated before starting the next layer
            let _ = send_raw(port, &format!("SC,4,{}\r", cfg.pen_up_pos));
            let _ = send_raw(port, &format!("SC,5,{}\r", cfg.pen_down_pos));
            let _ = send_raw(port, &format!("SP,1,{lift_sweep}\r"));
            std::thread::sleep(Duration::from_millis(cfg.pen_delay_ms as u64 + 80));
            queue_end = Instant::now();
            pen_is_down = false;
        }
        for poly in &layer.polylines {
            let Some(&first_pt) = poly.first() else {
                continue;
            };
            if poly.len() < 2 {
                continue;
            }
            status.current_path += 1;
            let _ = status_tx.send(status.clone());
            let (start_egg, start_pen) = to_steps(first_pt);
            let d_egg = start_egg - cur_egg;
            let d_pen = start_pen - cur_pen;
            let dist_sq = d_egg * d_egg + d_pen * d_pen;
            let needs_lift = !pen_is_down || dist_sq > min_lift_dist_sq;
            if needs_lift && pen_is_down {
                wait_for_queue(&mut queue_end);
                if let Err(e) = send_raw(port, &format!("SP,1,{lift_sweep}\r")) {
                    status.last_error = Some(e);
                    break 'outer_layers;
                }
                std::thread::sleep(Duration::from_millis(cfg.pen_delay_ms as u64 + 80));
                queue_end = Instant::now();
                pen_is_down = false;
            }
            if d_egg != 0 || d_pen != 0 {
                let move_speed = if pen_is_down {
                    cfg.draw_speed_steps_per_sec
                } else {
                    cfg.travel_speed_steps_per_sec
                };
                if let Err(e) = execute_move(
                    port,
                    d_pen,
                    d_egg,
                    move_speed,
                    &mut queue_end,
                    cmd_rx,
                    status_tx,
                    status,
                    &mut canceled,
                ) {
                    status.last_error = Some(e);
                    break 'outer_layers;
                }
                if canceled {
                    break 'outer_layers;
                }
                cur_egg = start_egg;
                cur_pen = start_pen;
                status.pos_egg = cur_egg;
                status.pos_pen = cur_pen;
            }
            if !pen_is_down {
                wait_for_queue(&mut queue_end);
                if let Err(e) = send_raw(port, &format!("SP,0,{}\r", cfg.pen_delay_ms)) {
                    status.last_error = Some(e);
                    break 'outer_layers;
                }
                std::thread::sleep(Duration::from_millis(cfg.pen_delay_ms as u64));
                queue_end = Instant::now();
                pen_is_down = true;
            }
            for &pt in &poly[1..] {
                let (next_egg, next_pen) = to_steps(pt);
                let seg_d_egg = next_egg - cur_egg;
                let seg_d_pen = next_pen - cur_pen;
                if seg_d_egg != 0 || seg_d_pen != 0 {
                    if let Err(e) = execute_move(
                        port,
                        seg_d_pen,
                        seg_d_egg,
                        cfg.draw_speed_steps_per_sec,
                        &mut queue_end,
                        cmd_rx,
                        status_tx,
                        status,
                        &mut canceled,
                    ) {
                        status.last_error = Some(e);
                        break 'outer_layers;
                    }
                    if canceled {
                        break 'outer_layers;
                    }
                    cur_egg = next_egg;
                    cur_pen = next_pen;
                    status.pos_egg = cur_egg;
                    status.pos_pen = cur_pen;
                }
            }
        }
    }
    // Lift pen at the end of the job and return to center (0, 0)
    wait_for_queue(&mut queue_end);
    let _ = send_raw(port, &format!("SP,1,{lift_sweep}\r"));
    std::thread::sleep(Duration::from_millis(cfg.pen_delay_ms as u64 + 80));
    queue_end = Instant::now();
    if cur_egg != 0 || cur_pen != 0 {
        let mut ignore_cancel = false;
        let _ = execute_move(
            port,
            -cur_pen,
            -cur_egg,
            cfg.travel_speed_steps_per_sec,
            &mut queue_end,
            cmd_rx,
            status_tx,
            status,
            &mut ignore_cancel,
        );
        wait_for_queue(&mut queue_end);
    }
    status.pos_egg = 0;
    status.pos_pen = 0;
    status.plot_state = PlotState::Idle;
    let _ = status_tx.send(status.clone());
}
fn wait_for_queue(queue_end: &mut Instant) {
    let now = Instant::now();
    if *queue_end > now {
        std::thread::sleep(*queue_end - now);
    }
    *queue_end = Instant::now();
}
#[allow(clippy::too_many_arguments)]
fn execute_move(
    port: &mut Box<dyn serialport::SerialPort>,
    d_pen: i32,
    d_egg: i32,
    speed_steps_per_sec: f64,
    queue_end: &mut Instant,
    cmd_rx: &Receiver<EbbCommand>,
    status_tx: &Sender<EbbStatus>,
    status: &mut EbbStatus,
    canceled: &mut bool,
) -> Result<(), String> {
    loop {
        while let Ok(cmd) = cmd_rx.try_recv() {
            match cmd {
                EbbCommand::TogglePause => {
                    status.plot_state = match status.plot_state {
                        PlotState::Plotting => PlotState::Paused,
                        PlotState::Paused => PlotState::Plotting,
                        other => other,
                    };
                    let _ = status_tx.send(status.clone());
                }
                EbbCommand::CancelPlot => {
                    *canceled = true;
                    return Ok(());
                }
                _ => {}
            }
        }
        if status.plot_state == PlotState::Paused {
            std::thread::sleep(Duration::from_millis(50));
            *queue_end = Instant::now();
        } else {
            break;
        }
    }
    let max_steps = d_pen.abs().max(d_egg.abs()) as f64;
    if max_steps < 1.0 {
        return Ok(());
    }
    let duration_ms = ((max_steps / speed_steps_per_sec.max(10.0)) * 1000.0)
        .round()
        .max(2.0) as u32;
    let max_lookahead = Duration::from_millis(2);
    let now = Instant::now();
    if *queue_end > now + max_lookahead {
        std::thread::sleep(*queue_end - (now + max_lookahead));
    }
    send_raw(port, &format!("SM,{duration_ms},{d_pen},{d_egg}\r"))?;
    let base = (*queue_end).max(Instant::now());
    *queue_end = base + Duration::from_millis(duration_ms as u64);
    Ok(())
}

fn send_raw(port: &mut Box<dyn serialport::SerialPort>, cmd: &str) -> Result<String, String> {
    port.write_all(cmd.as_bytes()).map_err(|e| e.to_string())?;
    port.flush().map_err(|e| e.to_string())?;
    let mut reader = BufReader::new(port.as_mut());
    let mut response = String::new();
    reader.read_line(&mut response).map_err(|e| e.to_string())?;
    Ok(response)
}
