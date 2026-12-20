use std::collections::HashMap;

use eframe::egui::{self};
use esp_networking::{
    CamCommand, FinCommand, FrontendCommand, FrontendResponse, MessageType, RemoteCommand,
};
use postcard::{from_bytes, to_slice};
use serialport::SerialPort;
use strum::{Display, EnumIter, IntoEnumIterator};

fn main() -> eframe::Result {
    env_logger::init();
    let options = eframe::NativeOptions {
        // viewport: egui::ViewportBuilder::default().with_inner_size([640.0, 480.0]),
        ..Default::default()
    };
    eframe::run_native(
        "ESP-NOW Frontend",
        options,
        Box::new(|_cc| Ok(Box::<App>::default())),
    )
}

#[derive(EnumIter, Display, PartialEq, Eq, Clone, Copy)]
enum CommandTarget {
    Fins,
    Cam,
}

struct HeliosPeer {
    addr: [u8; 6],
    current_cmd_target: CommandTarget,
    cmd: Option<RemoteCommand>,
}

struct SerialInfo {
    buf: [u8; 4096],
    idx: usize,
    length: Option<usize>,
}

impl Default for SerialInfo {
    fn default() -> Self {
        Self {
            buf: [0u8; 4096],
            idx: 0,
            length: None,
        }
    }
}

fn format_addr(addr: [u8; 6]) -> String {
    format!(
        "{:x}:{:x}:{:x}:{:x}:{:x}:{:x}",
        addr[0], addr[1], addr[2], addr[3], addr[4], addr[5]
    )
}

#[derive(Default)]
struct App {
    port_info: Option<serialport::SerialPortInfo>,
    baud: u32,
    port: Option<Box<dyn SerialPort>>,
    port_open_err: Option<serialport::Error>,
    cmd_fwd: bool,
    peers: HashMap<[u8; 3], HeliosPeer>,
    serial_info: SerialInfo,
}

impl App {
    fn handle_port_recv(&mut self) -> bool {
        if let Some(port) = self.port.as_mut() {
            if let Ok(n) = port.read(&mut self.serial_info.buf[self.serial_info.idx..]) {
                self.serial_info.idx += n;
                println!(
                    "Data: {}",
                    String::from_utf8_lossy(&self.serial_info.buf[0..self.serial_info.idx])
                );
                if self.serial_info.length.is_none() && self.serial_info.idx >= 4 {
                    self.serial_info.length = Some(u32::from_le_bytes(
                        self.serial_info.buf[0..4].try_into().unwrap(),
                    ) as usize);
                }
                if let Some(len) = self.serial_info.length
                    && self.serial_info.idx >= len + 4
                {
                    let resp: FrontendResponse =
                        from_bytes(&self.serial_info.buf[4..len + 4]).unwrap();

                    match resp {
                        FrontendResponse::Resp(message_type, addr) => match message_type {
                            MessageType::Join(name) => {
                                self.peers.insert(
                                    name,
                                    HeliosPeer {
                                        addr,
                                        current_cmd_target: if name == *b"FIN" {
                                            CommandTarget::Fins
                                        } else {
                                            CommandTarget::Cam
                                        },
                                        cmd: None,
                                    },
                                );
                            }
                            MessageType::Command(remote_command) => match remote_command {
                                esp_networking::RemoteCommand::CamResponse(command_response) => {
                                    todo!()
                                }
                                esp_networking::RemoteCommand::FinResponse(responses) => todo!(),
                                _ => unreachable!(), // This shouldn't happen
                            },
                            _ => unreachable!(), // This shouldn't happen
                        },
                        FrontendResponse::Timeout => todo!(),
                    }

                    self.serial_info
                        .buf
                        .copy_within((len + 4)..self.serial_info.idx, 0);
                    self.serial_info.idx = 0;
                    self.serial_info.length = None;
                }
            }
            true
        } else {
            false
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        egui::CentralPanel::default().show(ui, |ui| {
            ui.horizontal(|ui| {
                egui::ComboBox::from_label("Serial Port")
                    .selected_text(
                        self.port_info
                            .clone()
                            .map(|p| p.port_name)
                            .unwrap_or(String::from("")),
                    )
                    .show_ui(ui, |ui| {
                        for port in
                            serialport::available_ports().expect("Failed to get serialports")
                        {
                            ui.selectable_value(
                                &mut self.port_info,
                                Some(port.clone()),
                                port.port_name,
                            );
                        }
                    });

                egui::ComboBox::from_label("Baud")
                    .selected_text(self.baud.to_string())
                    .show_ui(ui, |ui| {
                        for b in [9600, 115200] {
                            ui.selectable_value(&mut self.baud, b, b.to_string());
                        }
                    });

                if let Some(p_info) = self.port_info.clone() {
                    if ui.button("Open").clicked() {
                        match serialport::new(p_info.port_name, self.baud).open() {
                            Ok(mut p) => {
                                let mut buf = [0u8; 4096];
                                let _ = p.read(&mut buf);
                                self.port = Some(p);
                                self.port_open_err = None;
                            }
                            Err(e) => {
                                self.port_open_err = Some(e);
                                self.port = None;
                            }
                        }
                    }
                }

                if let Some(port_open_err) = self.port_open_err.clone() {
                    ui.colored_label(
                        egui::Color32::RED,
                        format!("Failed to open serial port: {:?}", port_open_err),
                    );
                }
            });

            if let Some(port) = self.port.as_mut() {
                ui.separator();
                if ui.button("Setup network").clicked() {
                    let mut storage = [0u8; 4096];
                    let serialized = to_slice(
                        &FrontendCommand::Broadcast(MessageType::Rollcall),
                        &mut storage,
                    )
                    .unwrap();
                    port.write(
                        [
                            (serialized.len() as u32).to_le_bytes().as_slice(),
                            serialized,
                        ]
                        .concat()
                        .as_slice(),
                    )
                    .unwrap();
                }

                for (name, peer_info) in self.peers.iter_mut() {
                    egui::Window::new(String::from_utf8_lossy(name)).show(ui, |ui| {
                        ui.label(format_addr(peer_info.addr));

                        ui.horizontal(|ui| {
                            egui::ComboBox::from_label("Target")
                                .selected_text(peer_info.current_cmd_target.to_string())
                                .show_ui(ui, |ui| {
                                    for target in CommandTarget::iter() {
                                        ui.selectable_value(
                                            &mut peer_info.current_cmd_target,
                                            target,
                                            target.to_string(),
                                        );
                                    }
                                });
                            egui::ComboBox::from_label("Command")
                                .selected_text(match peer_info.current_cmd_target {
                                    CommandTarget::Fins => {
                                        if let Some(cmd) = peer_info.cmd {
                                            if let RemoteCommand::FinCommand(cmd, _) = cmd {
                                                cmd.to_string()
                                            } else {
                                                unreachable!()
                                            }
                                        } else {
                                            String::from("")
                                        }
                                    }
                                    CommandTarget::Cam => {
                                        if let Some(cmd) = peer_info.cmd {
                                            if let RemoteCommand::CamCommand(cmd) = cmd {
                                                cmd.to_string()
                                            } else {
                                                unreachable!()
                                            }
                                        } else {
                                            String::from("")
                                        }
                                    }
                                })
                                .show_ui(ui, |ui| match peer_info.current_cmd_target {
                                    CommandTarget::Fins => {
                                        for cmd in FinCommand::iter() {
                                            ui.selectable_value(
                                                &mut peer_info.cmd,
                                                Some(RemoteCommand::FinCommand(cmd, [true; 4])),
                                                cmd.to_string(),
                                            );
                                        }
                                    }
                                    CommandTarget::Cam => {
                                        for cmd in CamCommand::iter() {
                                            ui.selectable_value(
                                                &mut peer_info.cmd,
                                                Some(RemoteCommand::CamCommand(cmd)),
                                                cmd.to_string(),
                                            );
                                        }
                                    }
                                });
                            if let Some(RemoteCommand::FinCommand(_, selected_fins)) =
                                peer_info.cmd.as_mut()
                            {
                                for (i, s) in selected_fins.iter_mut().enumerate() {
                                    ui.checkbox(s, format!("Fin {}", i));
                                }
                            }
                            if ui.button("Send").clicked()
                                && let Some(cmd) = peer_info.cmd
                            {
                                let mut storage = [0u8; 4096];
                                let data = to_slice(
                                    &FrontendCommand::Send(
                                        MessageType::Command(cmd),
                                        peer_info.addr,
                                    ),
                                    &mut storage,
                                )
                                .unwrap();
                                port.write(
                                    [(data.len() as u32).to_le_bytes().as_slice(), data]
                                        .concat()
                                        .as_slice(),
                                )
                                .unwrap();
                            }
                        });
                    });
                }
            }
            if self.handle_port_recv() {
                ui.request_repaint_after_secs(0.5);
            };
        });
    }
}
