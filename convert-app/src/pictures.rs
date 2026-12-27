//! Las fotos de los coches: se leen en segundo plano y solo las que se ven.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};

use eframe::egui::{ColorImage, Context, TextureHandle, TextureOptions};

const WIDTH: u32 = 400;
/// Fotos en memoria. Las que llevan más tiempo sin verse se sueltan.
const KEEP: usize = 150;

enum Slot {
    Loading,
    Missing,
    Ready(TextureHandle),
}

pub struct Pictures {
    slots: HashMap<PathBuf, (Slot, u64)>,
    ask: Sender<PathBuf>,
    ready: Receiver<(PathBuf, Option<ColorImage>)>,
    frame: u64,
}

fn read(path: &Path) -> Option<ColorImage> {
    let image = image::ImageReader::open(path).ok()?.with_guessed_format().ok()?.decode().ok()?;
    let image = image.thumbnail(WIDTH, WIDTH).into_rgba8();
    let size = [image.width() as usize, image.height() as usize];
    Some(ColorImage::from_rgba_unmultiplied(size, &image))
}

impl Pictures {
    pub fn new(ctx: &Context) -> Self {
        let (ask, asked) = channel::<PathBuf>();
        let (send, ready) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            for path in asked {
                let image = read(&path);
                if send.send((path, image)).is_err() {
                    return;
                }
                ctx.request_repaint();
            }
        });
        Self { slots: HashMap::new(), ask, ready, frame: 0 }
    }

    pub fn update(&mut self, ctx: &Context) {
        self.frame += 1;
        while let Ok((path, image)) = self.ready.try_recv() {
            let slot = match image {
                Some(image) => Slot::Ready(ctx.load_texture(path.to_string_lossy(), image, TextureOptions::LINEAR)),
                None => Slot::Missing,
            };
            self.slots.insert(path, (slot, self.frame));
        }
        if self.slots.len() > KEEP {
            let mut seen: Vec<u64> = self.slots.values().map(|s| s.1).collect();
            seen.sort_unstable();
            let oldest = seen[seen.len() - KEEP];
            let frame = self.frame;
            self.slots.retain(|_, (slot, at)| *at >= oldest || *at + 2 > frame || matches!(slot, Slot::Loading));
        }
    }

    pub fn get(&mut self, path: &Path) -> Option<&TextureHandle> {
        let frame = self.frame;
        let (slot, at) = self.slots.entry(path.to_owned()).or_insert_with(|| {
            let _ = self.ask.send(path.to_owned());
            (Slot::Loading, frame)
        });
        *at = frame;
        match slot {
            Slot::Ready(texture) => Some(texture),
            _ => None,
        }
    }
}
