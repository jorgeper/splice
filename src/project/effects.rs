use super::{Effect, Project};
use std::fmt::Write;

// Give crop an affine expression for each interval between cursor samples.
// Commands use edited time, coordinates use the original capture, and a cut
// starts a new interval even if there was no sample at that exact frame.
fn follow(project: &Project, fx: &Effect, i: usize, left: u32, top: u32) -> String {
    let mut commands = String::new();
    let mut offset = 0;
    let points = &project.cursor;
    for clip in &project.edit.clips {
        let end = offset + (clip.end - clip.start);
        let mut at = offset.max(fx.start);
        while at < end.min(fx.end) {
            let source = clip.start + (at - offset);
            let index = points.partition_point(|p| p[0] <= source);
            let a = points[index.saturating_sub(1)];
            let b = points[index.min(points.len() - 1)];
            let span = (b[0] - a[0]).max(1);
            let time = (f64::from(at) - 0.5).max(0.) / f64::from(project.fps);
            write!(commands, "{time:.7} ").unwrap();
            for (axis, origin, dimension, delimiter) in [(1, left, "ow", ","), (2, top, "oh", ";")]
            {
                let delta = i64::from(b[axis]) - i64::from(a[axis]);
                let base = i64::from(a[axis]) - i64::from(origin);
                let shift = i64::from(source) - i64::from(a[0]) - i64::from(at);
                let name = if axis == 1 { "x" } else { "y" };
                write!(commands,"crop@zoom{i} {name} {base}+({delta})*(n+({shift}))/{span}-{dimension}/2{delimiter}").unwrap();
            }
            at = if index == points.len() {
                end
            } else {
                at.saturating_add(b[0] - source)
            };
        }
        offset = end;
    }
    format!("sendcmd=c='{commands}',")
}

pub(super) fn append(graph: &mut String, project: &Project) {
    let (x, y, w, h) = project
        .edit
        .frame_crop
        .map_or((0, 0, project.width, project.height), |r| {
            (r.x, r.y, r.width, r.height)
        });
    // Blend the outgoing composite before applying the new section's effects.
    let mut effects: Vec<_> = project.edit.effects.iter().collect();
    effects.sort_by_key(|e| e.kind != "dissolve");
    for (i, fx) in effects.into_iter().enumerate() {
        let start = fx.start;
        let last = fx.end - 1;
        let span = (last - start).max(1);
        let amount = fx.amount as f64 / 100.;
        let enabled = format!("enable='between(n,{start},{last})'");
        let t = format!("((T*{}-{start})/{span})", project.fps);
        let mut opacity = amount.to_string();
        let filter = match fx.kind.as_str() {
            "mono" => format!("hue=s={}", 1. - amount),
            "vivid" => format!("hue=s={}", 1. + 2. * amount),
            "hue" => format!("hue=h='360*{amount}*(n-{start})/{span}'"),
            "blur" => format!("gblur=sigma={}", 8. * amount),
            "negative" => "negate".into(),
            "fadeIn" | "fadeOut" => {
                opacity = if fx.kind == "fadeIn" {
                    format!("{amount}*(1-{t})")
                } else {
                    format!("{amount}*{t}")
                };
                "lutyuv=y=16:u=128:v=128".into()
            }
            "flash" => {
                opacity = format!("{amount}*sin(PI*{t})");
                "lutyuv=y=235:u=128:v=128".into()
            }
            "dissolve" => {
                opacity = format!("{amount}*(1-{t})");
                format!(
                    "loop=loop={}:size=1:start={},settb=1/{},setpts=N",
                    fx.end - start,
                    start - 1,
                    project.fps
                )
            }
            "zoom" | "follow" => {
                let cw = (w * 100 / fx.amount / 2 * 2).max(2);
                let ch = (h * 100 / fx.amount / 2 * 2).max(2);
                let commands = if fx.kind == "follow" {
                    follow(project, fx, i, x, y)
                } else {
                    String::new()
                };
                opacity = "1".into();
                format!("{commands}crop@zoom{i}={cw}:{ch},scale={w}:{h},setsar=1")
            }
            _ => unreachable!("validated effect"),
        };
        if matches!(fx.kind.as_str(), "mono" | "vivid" | "hue" | "blur") {
            if amount > 0. {
                write!(graph, ",{filter}:{enabled}").unwrap();
            }
        } else {
            write!(graph,",split[basefx{i}][fx{i}];[fx{i}]{filter}[processed{i}];[basefx{i}][processed{i}]blend=shortest=1:all_expr='A+(B-A)*({opacity})':{enabled}").unwrap();
        }
    }
}
