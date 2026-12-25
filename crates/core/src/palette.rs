//! Cores de perfil que não se repetem.

use std::collections::HashSet;

pub(crate) type Rgb = [u8; 3];

/// As prontas da tela (`ui/src/ColorField.tsx`), a da casa primeiro.
const READY: [&str; 24] = [
    "#e0a526", "#e5484d", "#c2476b", "#d6409f", "#f09ab5", "#b98ae6", "#8a5bc7", "#6a4bd8", "#2b4a9b", "#4a74d1", "#3b9eff", "#5bc4cf",
    "#2f95a8", "#1f7a6d", "#3cc38a", "#4b9b5a", "#2f6b3f", "#9bbf3b", "#f2d04c", "#f07c28", "#d9633b", "#8d6242", "#7b8794", "#4d5762",
];
/// Mais perto do que isto, duas cores se confundem de longe.
const ALIKE: f32 = 0.06;

/// `#aabbcc` ou `#abc`.
pub(crate) fn parse(color: &str) -> Option<Rgb> {
    let x = color.trim().strip_prefix('#').filter(|x| x.is_ascii())?;
    let part = |at: usize, n: usize| u8::from_str_radix(&x[at..at + n], 16).ok();
    match x.len() {
        3 => Some([part(0, 1)? * 17, part(1, 1)? * 17, part(2, 1)? * 17]),
        6 => Some([part(0, 2)?, part(2, 2)?, part(4, 2)?]),
        _ => None,
    }
}

pub(crate) fn hex([r, g, b]: Rgb) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}

/// Em OKLab, onde a distância acompanha o que o olho vê: claridade, verde-vermelho e azul-amarelo.
pub(crate) fn lab(c: Rgb) -> [f32; 3] {
    let [r, g, b] = c.map(|v| {
        let v = v as f32 / 255.0;
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    });
    let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    [
        0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
        1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
    ]
}

/// Nada, se a tela não tem essa cor.
fn rgb([l, a, b]: [f32; 3]) -> Option<Rgb> {
    let lms = [l + 0.396_337_78 * a + 0.215_803_76 * b, l - 0.105_561_346 * a - 0.063_854_17 * b, l - 0.089_484_18 * a - 1.291_485_5 * b].map(|v| v * v * v);
    let out = [
        4.076_741_7 * lms[0] - 3.307_711_6 * lms[1] + 0.230_969_94 * lms[2],
        -1.268_438 * lms[0] + 2.609_757_4 * lms[1] - 0.341_319_4 * lms[2],
        -0.004_196_086_3 * lms[0] - 0.703_418_6 * lms[1] + 1.707_614_7 * lms[2],
    ];
    out.iter().all(|v| (-0.001..=1.001).contains(v)).then(|| {
        out.map(|v| {
            let v = v.clamp(0.0, 1.0);
            ((if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }) * 255.0).round() as u8
        })
    })
}

pub(crate) fn mix(a: Rgb, b: Rgb, much: f32) -> Rgb {
    std::array::from_fn(|i| (a[i] as f32 + (b[i] as f32 - a[i] as f32) * much).round() as u8)
}

/// Escolhe, uma após a outra, a cor mais diferente das que já existem.
pub(crate) struct Colors {
    /// Cada uma com a distância até a usada mais parecida. As prontas vêm antes.
    free: Vec<(Rgb, [f32; 3], f32)>,
    used: HashSet<Rgb>,
}

impl Colors {
    pub fn new<'a>(used: impl IntoIterator<Item = &'a str>) -> Self {
        let ready = READY.iter().filter_map(|c| parse(c));
        let more = (0..72).flat_map(|h| {
            let (sin, cos) = (h as f32 * 5.0).to_radians().sin_cos();
            [0.48, 0.55, 0.62, 0.69, 0.76, 0.83].into_iter().flat_map(move |l| [0.07, 0.11, 0.15, 0.19].into_iter().filter_map(move |c| rgb([l, c * cos, c * sin])))
        });
        let mut me = Self { free: ready.chain(more).map(|c| (c, lab(c), f32::MAX)).collect(), used: HashSet::new() };
        used.into_iter().filter_map(parse).for_each(|c| me.take(c));
        me
    }

    fn take(&mut self, c: Rgb) {
        if self.used.insert(c) {
            let at = lab(c);
            for (_, there, near) in &mut self.free {
                *near = near.min(at.iter().zip(*there).map(|(a, b)| (a - b).powi(2)).sum::<f32>().sqrt());
            }
        }
    }

    pub fn next(&mut self) -> String {
        // Na primeira vez todas empatam, e vale a da casa.
        let best = |all: &[(Rgb, [f32; 3], f32)]| all.iter().rev().max_by(|a, b| a.2.total_cmp(&b.2)).map(|x| (x.0, x.2));
        let found = best(&self.free[..READY.len()]).filter(|x| x.1 >= ALIKE).or_else(|| best(&self.free)).filter(|x| x.1 > 0.0).map(|x| x.0);
        // Com milhares de perfis as escolhidas acabam, mas ainda há milhões de outras.
        let color = found.or_else(|| (1..1u32 << 24).map(|i| i.wrapping_mul(4099)).map(|n| [(n >> 16) as u8 | 64, (n >> 8) as u8 | 64, n as u8 | 64]).find(|c| !self.used.contains(c))).unwrap_or([224, 165, 38]);
        self.take(color);
        hex(color)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cada_perfil_novo_tem_uma_cor_so_dele() {
        let mut c = Colors::new([]);
        let first: Vec<String> = (0..24).map(|_| c.next()).collect();
        assert_eq!(first[0], READY[0], "a primeira é a da casa");
        assert!(first[..12].iter().all(|c| READY.contains(&c.as_str())), "enquanto há, usa as prontas: {first:?}");
        let near = |all: &[String]| {
            let all: Vec<_> = all.iter().map(|c| lab(parse(c).unwrap())).collect();
            all.iter().enumerate().flat_map(|(i, a)| all[..i].iter().map(move |b| a.iter().zip(b).map(|(a, b)| (a - b).powi(2)).sum::<f32>().sqrt())).fold(f32::MAX, f32::min)
        };
        assert!(near(&first) >= ALIKE, "duas das primeiras 24 se confundem: {}", near(&first));
        // Depois de uns 3000 perfis, todos os outros saíam da mesma cor.
        let rest: Vec<String> = (0..5000).map(|_| c.next()).collect();
        let all: HashSet<&String> = first.iter().chain(&rest).collect();
        assert_eq!(all.len(), 5024, "cor repetida");
    }

    #[test]
    fn respeita_as_que_ja_existem() {
        let mut c = Colors::new(["#E0A526", "#e0a526", "não é cor", "", "#fff"]);
        let new: Vec<String> = (0..50).map(|_| c.next()).collect();
        assert!(!new.contains(&"#e0a526".to_string()), "{new:?}");
        assert_eq!((parse("#abc"), parse("#0a0B0c"), parse("abc"), parse("#ab"), parse("#ação12")), (Some([170, 187, 204]), Some([10, 11, 12]), None, None, None));
        for c in READY { assert_eq!(rgb(lab(parse(c).unwrap())).map(hex).as_deref(), Some(c), "ida e volta"); }
    }
}
