use crate::{
    render::{wh, Backdrop, Renderer},
    scene::{recording, Pose},
};
use harbor_dock_optics::Mode;
use std::{
    fs::{self, File},
    io::{BufWriter, Write},
    path::Path,
};
pub fn bmp(path: &Path, pix: &[u32], size: [usize; 2]) -> Result<(), String> {
    let [w, h] = size;
    let mut f =
        BufWriter::new(File::create_new(path).map_err(|e| format!("{}: {e}", path.display()))?);
    let bytes = (w * h * 4) as u32;
    let mut b = b"BM".to_vec();
    for i in [
        54 + bytes,
        0,
        54,
        40,
        w as u32,
        (-(h as i32)) as u32,
        0x00200001,
        0,
        bytes,
        3780,
        3780,
        0,
        0,
    ] {
        b.extend(i.to_le_bytes());
    }
    f.write_all(&b).map_err(|e| e.to_string())?;
    let mut row = Vec::with_capacity(w * 4);
    for line in pix.chunks_exact(w) {
        row.clear();
        for v in line {
            row.extend(v.to_le_bytes());
        }
        f.write_all(&row).map_err(|e| e.to_string())?;
    }
    f.flush().map_err(|e| e.to_string())
}
pub fn capture(dir: &Path) -> Result<(), String> {
    fs::create_dir(dir).map_err(|e| format!("请指定一个新目录：{}: {e}", dir.display()))?;
    let mut engine = Renderer::new()?;
    let mut geo = String::from("pose\tdpi\tindex\tx\ty\twidth\theight\n");
    for dpi in [96, 120, 144] {
        let plain = engine.frame(
            &recording(Pose::Rest),
            dpi,
            Mode::Transparent,
            Backdrop::Harbor,
            true,
            false,
        )?;
        bmp(&dir.join(format!("harbor-{dpi}.bmp")), &plain, wh(dpi))?;
        for (label, pose) in [
            ("rest", Pose::Rest),
            ("hover", Pose::Hover),
            ("return", Pose::Return),
        ] {
            let scene = recording(pose);
            for (i, r) in scene.slots.iter().enumerate() {
                geo += &format!(
                    "{label}\t{dpi}\t{i}\t{}\t{}\t{}\t{}\n",
                    r.x, r.y, r.width, r.height
                );
            }
            for (layer, icons) in [("", true), ("-base", false)] {
                let p = engine.frame(&scene, dpi, Mode::Liquid, Backdrop::Harbor, true, icons)?;
                bmp(&dir.join(format!("{label}-{dpi}{layer}.bmp")), &p, wh(dpi))?;
            }
        }
    }
    for (label, mode) in [
        ("liquid", Mode::Liquid),
        ("frosted", Mode::Frosted),
        ("transparent", Mode::Transparent),
        ("solid", Mode::Solid),
    ] {
        let p = engine.frame(&recording(Pose::Rest), 96, mode, Backdrop::Grid, true, true)?;
        bmp(&dir.join(format!("grid-{label}.bmp")), &p, wh(96))?;
        let plain = engine.frame(
            &recording(Pose::Rest),
            96,
            mode,
            Backdrop::Grid,
            true,
            false,
        )?;
        bmp(&dir.join(format!("grid-{label}-base.bmp")), &plain, wh(96))?;
    }
    fs::write(dir.join("geometry.tsv"), geo).map_err(|e| e.to_string())
}

/// Thirty samples per second from a sixty-Hz simulation; the GIF is not tweened.
pub fn motion(dir: &Path) -> Result<(), String> {
    fs::create_dir(dir).map_err(|e| e.to_string())?;
    let mut s = recording(Pose::Rest);
    let mut engine = Renderer::new()?;
    let mut times = String::from("frame\tcompose_us\n");
    for n in 0..144 {
        let phase = match n {
            0..=11 => None,
            12..=47 => Some(254. + (n - 12) as f32 * 8.),
            48..=77 => Some(534. - (n - 48) as f32 * 5.),
            78..=97 => Some(389.),
            _ => None,
        };
        s.pointer(phase.map(|x| (x, 120.)));
        s.step(1. / 60., false);
        if n % 2 == 0 {
            let start = std::time::Instant::now();
            let p = engine.frame(&s, 96, Mode::Liquid, Backdrop::Harbor, true, true)?;
            times.push_str(&format!("{}\t{}\n", n / 2, start.elapsed().as_micros()));
            bmp(&dir.join(format!("{:03}.bmp", n / 2)), &p, wh(96))?;
        }
    }
    fs::write(dir.join("timing.tsv"), times).map_err(|e| e.to_string())
}
