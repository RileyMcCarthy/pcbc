//! A copper decision as the `layout.core.star` line the language reads back (`pcbc draw` writes these): one line per
//! Track or Via, every coordinate at most six decimals of a mm.

use pcbc_model::copper::{Track, ViaDecl};
use pcbc_model::layout::mm_text;

fn q(s: &str) -> String {
    format!("{s:?}")
}

/// `Track("NET", id="…", layer="…", pts=[(x, y), …], width=…, link="…")`.
pub fn track_line(t: &Track) -> String {
    let pts = t.pts.iter().map(|p| format!("({}, {})", mm_text(p.0), mm_text(p.1))).collect::<Vec<_>>().join(", ");
    let mut s = format!("Track({}, id={}, layer={}, pts=[{pts}]", q(&t.net), q(&t.id), q(&t.layer));
    if let Some(w) = t.width {
        s.push_str(&format!(", width={}", mm_text(w)));
    }
    if let Some(l) = &t.link {
        s.push_str(&format!(", link={}", q(&l.to_string())));
    }
    s.push(')');
    s
}

/// `Via("NET", id="…", at=(x, y), drill=…, diameter=…, link="…")`.
pub fn via_line(v: &ViaDecl) -> String {
    let mut s = format!("Via({}, id={}, at=({}, {})", q(&v.net), q(&v.id), mm_text(v.at_nm.0), mm_text(v.at_nm.1));
    if let Some(d) = v.drill {
        s.push_str(&format!(", drill={}", mm_text(d)));
    }
    if let Some(d) = v.diameter {
        s.push_str(&format!(", diameter={}", mm_text(d)));
    }
    if let Some(l) = &v.link {
        s.push_str(&format!(", link={}", q(&l.to_string())));
    }
    s.push(')');
    s
}
