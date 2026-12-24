//! O bichinho de cada perfil. É desenhado aqui mesmo, sem pedir nada a site nenhum: um número escolhe as peças, e o mesmo número com a
//! mesma cor dá sempre o mesmo desenho.

use crate::palette::{lab, mix, Rgb};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use std::fmt::Write;

const LOOKS: u64 = 6 * 7 * 6 * 6 * 5 * 5;
const WHITE: Rgb = [255, 255, 255];
const INK: Rgb = [43, 36, 51];

type P = [f32; 2];

/// Medidas num quadrado de 100 por 100.
enum Form {
    Ellipse { at: P, r: P },
    /// Com os cantos arredondados por fora.
    Polygon { points: Vec<P>, round: f32 },
    Line { points: Vec<P>, width: f32 },
}

pub(crate) struct Shape {
    form: Form,
    color: Rgb,
}

/// Qual dos desenhos um número dá: números diferentes podem cair no mesmo.
pub(crate) fn look(seed: u32) -> u64 {
    let mut n = (seed as u64).wrapping_add(0x9e37_79b9_7f4a_7c15);
    n = (n ^ (n >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    n = (n ^ (n >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    (n ^ (n >> 31)) % LOOKS
}

/// O de quem ainda não tem um: sai do id, e por isso não muda.
pub(crate) fn seed_of(avatar: u32, id: &str) -> u32 {
    if avatar != 0 { avatar } else { id.bytes().fold(0x811c_9dc5, |h: u32, b| (h ^ b as u32).wrapping_mul(0x0100_0193)) }
}

/// Um que ninguém está usando.
pub(crate) fn fresh(used: &std::collections::HashSet<u64>) -> u32 {
    let mut seed = 1;
    for _ in 0..200 {
        seed = (uuid::Uuid::new_v4().as_u128() as u32).max(1);
        if !used.contains(&look(seed)) {
            break;
        }
    }
    seed
}

fn turned(at: P, r: P, from: f32, to: f32) -> Vec<P> {
    (0..=12).map(|i| {
        let (sin, cos) = (from + (to - from) * i as f32 / 12.0).to_radians().sin_cos();
        [at[0] + r[0] * cos, at[1] + r[1] * sin]
    }).collect()
}

/// A mesma peça do outro lado do rosto.
fn mirror(points: &[P]) -> Vec<P> {
    points.iter().map(|p| [100.0 - p[0], p[1]]).collect()
}

/// `back` é a cor do hexágono do fundo.
pub(crate) fn draw(seed: u32, color: Rgb, back: Rgb) -> Vec<Shape> {
    let mut n = look(seed);
    let mut part = |of: u64| { let x = n % of; n /= of; x };
    let (body, ears, eyes, mouth, extra, tint) = (part(6), part(7), part(6), part(6), part(5), part(5));
    let edge = mix(color, INK, 0.62);
    // Creme ou um tom claro de outra parte do círculo das cores.
    let skin = match tint {
        0 => mix(color, WHITE, 0.72),
        1 => [255, 236, 206],
        2 => [206, 238, 226],
        3 => [226, 221, 252],
        _ => [255, 217, 217],
    };
    let shade = mix(skin, color, 0.45);
    let mut out = vec![Shape { form: Form::Polygon { points: vec![[50.0, 8.0], [86.4, 29.0], [86.4, 71.0], [50.0, 92.0], [13.6, 71.0], [13.6, 29.0]], round: 7.0 }, color: back }];
    // Cada peça da cabeça leva um contorno, que a separa de qualquer fundo.
    let ellipse = |at: P, r: P| Form::Ellipse { at, r };
    let mut solid = |parts: Vec<(Form, Rgb)>| {
        const W: f32 = 3.2;
        for (form, _) in &parts {
            let form = match form {
                Form::Ellipse { at, r } => Form::Ellipse { at: *at, r: [r[0] + W, r[1] + W] },
                Form::Polygon { points, round } => Form::Polygon { points: points.clone(), round: round + W },
                Form::Line { points, width } => Form::Line { points: points.clone(), width: width + 2.0 * W },
            };
            out.push(Shape { form, color: edge });
        }
        out.extend(parts.into_iter().map(|(form, color)| Shape { form, color }));
    };
    let both = |points: Vec<P>, round: f32| { let other = mirror(&points); [Form::Polygon { points, round }, Form::Polygon { points: other, round }] };
    solid(match ears {
        0 => vec![],
        // De gato, de urso, de coelho, antenas, chifres e um broto.
        1 => both(vec![[29.0, 46.0], [31.0, 26.0], [47.0, 36.0]], 3.0).into_iter().map(|f| (f, skin)).collect(),
        2 => vec![(ellipse([30.0, 37.0], [9.5, 9.5]), skin), (ellipse([70.0, 37.0], [9.5, 9.5]), skin), (ellipse([30.0, 37.0], [4.5, 4.5]), shade), (ellipse([70.0, 37.0], [4.5, 4.5]), shade)],
        3 => vec![(ellipse([40.0, 28.0], [6.5, 15.0]), skin), (ellipse([60.0, 28.0], [6.5, 15.0]), skin), (ellipse([40.0, 29.0], [2.6, 10.0]), shade), (ellipse([60.0, 29.0], [2.6, 10.0]), shade)],
        4 => vec![
            (Form::Line { points: vec![[43.0, 38.0], [38.0, 22.0]], width: 1.0 }, edge), (Form::Line { points: vec![[57.0, 38.0], [62.0, 22.0]], width: 1.0 }, edge),
            (ellipse([37.5, 20.5], [4.5, 4.5]), skin), (ellipse([62.5, 20.5], [4.5, 4.5]), skin),
        ],
        5 => both(vec![[31.0, 42.0], [25.0, 25.0], [41.0, 36.0]], 1.5).into_iter().map(|f| (f, WHITE)).collect(),
        _ => vec![
            (Form::Line { points: vec![[50.0, 38.0], [50.0, 25.0]], width: 1.0 }, edge),
            (ellipse([43.0, 21.5], [7.0, 4.0]), [139, 201, 111]), (ellipse([57.0, 21.5], [7.0, 4.0]), [139, 201, 111]),
        ],
    });
    solid(vec![(match body {
        0 => ellipse([50.0, 57.0], [26.0, 25.0]),
        1 => Form::Polygon { points: vec![[34.0, 42.0], [66.0, 42.0], [66.0, 72.0], [34.0, 72.0]], round: 9.0 },
        2 => ellipse([50.0, 58.0], [30.0, 21.5]),
        3 => ellipse([50.0, 57.0], [22.0, 27.0]),
        4 => Form::Polygon { points: vec![[50.0, 37.0], [67.0, 47.0], [67.0, 67.0], [50.0, 77.0], [33.0, 67.0], [33.0, 47.0]], round: 6.0 },
        _ => Form::Polygon { points: vec![[41.0, 43.0], [59.0, 43.0], [66.0, 70.0], [34.0, 70.0]], round: 10.0 },
    }, skin)]);
    let mut add = |form: Form, color: Rgb| out.push(Shape { form, color });
    match extra {
        0 => {}
        1 => for x in [33.5, 66.5] { add(ellipse([x, 63.0], [4.6, 3.2]), mix(skin, [255, 96, 116], 0.55)) },
        2 => for (x, y, r) in [(44.0, 41.0, 3.0), (52.5, 39.0, 2.2), (59.0, 42.5, 2.6)] { add(ellipse([x, y], [r, r]), shade) },
        3 => add(Form::Line { points: vec![[43.0, 36.0], [47.0, 42.0], [50.0, 35.5], [53.5, 42.0], [57.0, 36.0]], width: 3.0 }, edge),
        _ => for x in [31.0, 34.5, 65.5, 69.0] { add(ellipse([x, if x == 31.0 || x == 69.0 { 61.0 } else { 64.5 }], [1.3, 1.3]), edge) },
    }
    match eyes {
        0 => for x in [40.5, 59.5] { add(ellipse([x, 54.0], [3.7, 4.4]), INK); add(ellipse([x + 1.2, 52.2], [1.3, 1.3]), WHITE) },
        1 => for x in [40.0, 60.0] { add(ellipse([x, 53.5], [7.6, 7.6]), INK); add(ellipse([x, 53.5], [6.0, 6.0]), WHITE); add(ellipse([x + 1.0, 54.0], [3.2, 3.2]), INK) },
        2 => { add(ellipse([50.0, 52.0], [10.6, 10.6]), INK); add(ellipse([50.0, 52.0], [8.8, 8.8]), WHITE); add(ellipse([50.0, 53.0], [4.6, 4.6]), INK); add(ellipse([51.8, 51.0], [1.5, 1.5]), WHITE) }
        3 => for x in [40.0, 60.0] { add(Form::Line { points: turned([x, 52.0], [5.0, 4.0], 15.0, 165.0), width: 2.8 }, INK) },
        4 => for x in [40.0, 60.0] { add(Form::Line { points: turned([x, 56.0], [4.8, 4.8], 195.0, 345.0), width: 2.8 }, INK) },
        _ => {
            add(Form::Line { points: vec![[40.0, 53.0], [60.0, 53.0]], width: 2.4 }, INK);
            for x in [39.5, 60.5] { add(ellipse([x, 53.5], [8.6, 8.0]), INK); add(ellipse([x, 53.5], [6.4, 5.8]), WHITE); add(ellipse([x, 54.0], [2.6, 2.9]), INK) }
        }
    }
    match mouth {
        0 => add(Form::Line { points: turned([50.0, 63.0], [6.5, 5.0], 10.0, 170.0), width: 2.6 }, INK),
        1 => { add(Form::Polygon { points: turned([50.0, 64.5], [6.0, 7.0], 0.0, 180.0), round: 1.4 }, INK); add(ellipse([50.0, 70.0], [3.2, 1.9]), [240, 110, 120]) }
        2 => add(ellipse([50.0, 67.0], [2.9, 3.4]), INK),
        3 => add(Form::Line { points: vec![[45.0, 67.0], [55.0, 67.0]], width: 2.6 }, INK),
        4 => for x in [46.3, 53.7] { add(Form::Line { points: turned([x, 65.0], [3.7, 3.4], 0.0, 180.0), width: 2.4 }, INK) },
        _ => { add(Form::Line { points: turned([50.0, 63.5], [7.0, 4.5], 10.0, 170.0), width: 2.6 }, INK); add(Form::Polygon { points: vec![[51.5, 68.0], [55.0, 67.0], [54.2, 71.0]], round: 0.5 }, WHITE) }
    }
    out
}

pub(crate) fn svg(shapes: &[Shape]) -> String {
    let mut s = String::from(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">"#);
    let list = |points: &[P]| points.iter().map(|p| format!("{:.1},{:.1}", p[0], p[1])).collect::<Vec<_>>().join(" ");
    for Shape { form, color } in shapes {
        let c = crate::palette::hex(*color);
        // Escrever num texto não falha.
        let _ = match form {
            Form::Ellipse { at, r } => write!(s, r#"<ellipse cx="{:.1}" cy="{:.1}" rx="{:.1}" ry="{:.1}" fill="{c}"/>"#, at[0], at[1], r[0], r[1]),
            Form::Polygon { points, round } => write!(s, r#"<polygon points="{}" fill="{c}" stroke="{c}" stroke-width="{:.1}" stroke-linejoin="round"/>"#, list(points), round * 2.0),
            Form::Line { points, width } => write!(s, r#"<polyline points="{}" fill="none" stroke="{c}" stroke-width="{width:.1}" stroke-linecap="round" stroke-linejoin="round"/>"#, list(points)),
        };
    }
    s + "</svg>"
}

/// Distância ao quadrado até a reta entre `a` e `b`.
fn far(p: P, a: P, b: P) -> f32 {
    let (d, q) = ([b[0] - a[0], b[1] - a[1]], [p[0] - a[0], p[1] - a[1]]);
    let t = ((q[0] * d[0] + q[1] * d[1]) / (d[0] * d[0] + d[1] * d[1]).max(1e-6)).clamp(0.0, 1.0);
    (q[0] - d[0] * t).powi(2) + (q[1] - d[1] * t).powi(2)
}

fn covers(form: &Form, p: P) -> bool {
    match form {
        Form::Ellipse { at, r } => ((p[0] - at[0]) / r[0]).powi(2) + ((p[1] - at[1]) / r[1]).powi(2) <= 1.0,
        Form::Polygon { points, round } => {
            let sides = || points.iter().zip(points.iter().cycle().skip(1));
            let inside = sides().filter(|(a, b)| (a[1] > p[1]) != (b[1] > p[1]) && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0]).count() % 2 == 1;
            inside || sides().any(|(a, b)| far(p, *a, *b) <= round * round)
        }
        Form::Line { points, width } => points.windows(2).any(|x| far(p, x[0], x[1]) <= width * width / 4.0),
    }
}

/// Os pontos de um quadrado de `size`, com a cor já multiplicada pela opacidade: vermelho, verde, azul e opacidade.
pub(crate) fn pixels(shapes: &[Shape], size: usize) -> Vec<[f32; 4]> {
    const FINE: usize = 4;
    let step = 100.0 / (size * FINE) as f32;
    (0..size * size).map(|i| {
        let mut sum = [0.0; 4];
        for k in 0..FINE * FINE {
            let p = [((i % size * FINE + k % FINE) as f32 + 0.5) * step, ((i / size * FINE + k / FINE) as f32 + 0.5) * step];
            if let Some(s) = shapes.iter().rev().find(|s| covers(&s.form, p)) {
                (0..3).for_each(|c| sum[c] += s.color[c] as f32 / 255.0);
                sum[3] += 1.0;
            }
        }
        sum.map(|v| v / (FINE * FINE) as f32)
    }).collect()
}

/// O de um perfil, pronto para a tela.
pub fn image(id: &str, avatar: u32, color: &str) -> String {
    let color = crate::palette::parse(color).unwrap_or([224, 165, 38]);
    format!("data:image/svg+xml;base64,{}", B64.encode(svg(&draw(seed_of(avatar, id), color, color))))
}

/// A tinta que se lê em cima desta cor.
pub(crate) fn ink_over(c: Rgb) -> Rgb {
    if lab(c)[0] > 0.68 { INK } else { WHITE }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn cada_numero_da_um_desenho_que_nao_muda() {
        let of = |seed: u32| svg(&draw(seed, [224, 165, 38], [224, 165, 38]));
        assert_eq!(of(7), of(7));
        let all: HashSet<String> = (1..400).map(of).collect();
        assert!(all.len() > 380, "só {} desenhos diferentes em 399", all.len());
        assert!(all.iter().all(|s| s.starts_with("<svg") && s.ends_with("</svg>") && !s.contains("NaN")));
    }

    #[test]
    fn quem_nao_tem_avatar_ganha_um_pelo_id_e_o_novo_nao_repete() {
        assert_eq!((seed_of(0, "abc"), seed_of(9, "abc")), (seed_of(0, "abc"), 9));
        assert_ne!(seed_of(0, "abc"), seed_of(0, "abd"));
        let mut used = HashSet::new();
        for _ in 0..500 { assert!(used.insert(look(fresh(&used))), "avatar repetido"); }
    }

    #[test]
    fn a_imagem_da_plaquinha_segue_o_desenho() {
        let red = [200, 30, 30];
        let px = pixels(&draw(3, red, red), 32);
        let at = |x: usize, y: usize| px[y * 32 + x];
        assert_eq!((at(0, 0)[3], at(31, 31)[3]), (0.0, 0.0), "fora do hexágono é transparente");
        assert!(at(16, 16)[3] == 1.0 && (at(4, 16)[0] - 200.0 / 255.0).abs() < 0.01, "{:?}", at(4, 16));
        assert!(px.iter().all(|p| p[..3].iter().all(|c| *c <= p[3] + 1e-4)), "a cor não passa da opacidade");
    }
}
