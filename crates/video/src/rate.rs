//! Control de caudal: qué calidad pedir en cada imagen para que el vídeo
//! ocupe lo que la red admite.
//!
//! Muchas gráficas solo comprimen a calidad fija, así que el caudal se
//! gobierna aquí. La idea: cada paso de calidad cambia el tamaño en una
//! proporción conocida (seis pasos lo reducen a la mitad), de modo que con
//! lo que ocuparon las últimas imágenes se sabe qué calidad dará el tamaño
//! que toca. Lo que se gasta de más se devuelve en el medio segundo
//! siguiente, y al revés.

/// Pasos de calidad que reducen el tamaño a la mitad.
const HALVING: f64 = 6.0;
/// Lo más que cambia la calidad de una imagen a la siguiente.
const MAX_STEP: f64 = 3.0;
/// En cuánto tiempo se compensa lo gastado de más o de menos.
const RECOVER_SECONDS: f64 = 0.5;
/// Cuánto de lo gastado de más se llega a devolver, en segundos de caudal.
/// Más allá se perdona: mejor un pico que un segundo entero de mala imagen.
const DEBT_SECONDS: f64 = 0.5;
/// Cuánto de lo no gastado se puede usar más tarde, en segundos de caudal.
const SAVINGS_SECONDS: f64 = 0.1;
/// Peso de la última imagen al estimar lo que cuesta la escena.
const LEARN: f64 = 0.2;

#[derive(Debug, Clone)]
pub struct RateControl {
    /// Bits que tocan por imagen.
    budget: f64,
    fps: f64,
    min: f64,
    max: f64,
    quality: f64,
    /// Bits que ocuparía una imagen de la escena actual a calidad cero.
    cost: Option<f64>,
    /// Bits gastados por encima (positivo) o por debajo de lo que tocaba.
    debt: f64,
}

impl RateControl {
    /// `bitrate` en bits por segundo; `quality` es con la que se empieza y
    /// `range`, entre qué valores puede moverse.
    pub fn new(bitrate: u64, fps: u32, quality: u32, range: (u32, u32)) -> Self {
        let (min, max) = (range.0.clamp(1, 51) as f64, range.1.clamp(1, 51) as f64);
        RateControl {
            budget: bitrate as f64 / fps.max(1) as f64,
            fps: fps.max(1) as f64,
            min: min.min(max),
            max,
            quality: (quality as f64).clamp(min.min(max), max),
            cost: None,
            debt: 0.0,
        }
    }

    /// Cambia el objetivo, por ejemplo cuando la red empeora.
    pub fn set_bitrate(&mut self, bitrate: u64) {
        self.budget = bitrate as f64 / self.fps;
    }

    /// Calidad para la próxima imagen.
    pub fn quality(&self) -> u32 {
        self.quality.round() as u32
    }

    /// Apunta lo que ocupó la imagen recién comprimida (con la calidad que
    /// dio [`quality`](Self::quality)) y decide la de la siguiente.
    pub fn frame(&mut self, bytes: usize, key: bool) -> u32 {
        let bits = bytes as f64 * 8.0;
        let used = self.quality.round();
        // La deuda no se acumula sin límite: tras un tramo muy malo no se
        // castiga la calidad durante segundos. Lo ahorrado cuenta mucho
        // menos, o una escena fácil daría permiso para un atracón después.
        let second = self.budget * self.fps;
        self.debt = (self.debt + bits - self.budget)
            .clamp(-second * SAVINGS_SECONDS, second * DEBT_SECONDS);
        // Las imágenes completas pesan varias veces más y no dicen cuánto
        // cuesta una normal: cuentan para la deuda, no para la estimación.
        if !key && bits > 0.0 {
            let seen = bits * 2f64.powf(used / HALVING);
            self.cost = Some(match self.cost {
                Some(cost) => cost + (seen - cost) * LEARN,
                None => seen,
            });
        }
        let Some(cost) = self.cost else {
            return self.quality();
        };
        let recover = self.debt / (self.fps * RECOVER_SECONDS);
        let want = (self.budget - recover).max(self.budget * 0.2);
        let ideal = HALVING * (cost / want).log2();
        let step = (ideal - self.quality).clamp(-MAX_STEP, MAX_STEP);
        self.quality = (self.quality + step).clamp(self.min, self.max);
        self.quality()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Compresor de mentira: el tamaño depende de la escena y de la calidad
    /// como en uno real.
    fn size(cost: f64, quality: u32) -> usize {
        (cost / 2f64.powf(quality as f64 / HALVING) / 8.0) as usize
    }

    fn run(rc: &mut RateControl, cost: f64, frames: usize, fps: usize) -> f64 {
        let mut bytes = 0;
        for i in 0..frames {
            let key = i % (fps * 2) == 0;
            let quality = rc.quality();
            let n = size(if key { cost * 6.0 } else { cost }, quality);
            bytes += n;
            rc.frame(n, key);
        }
        bytes as f64 * 8.0 / (frames as f64 / fps as f64)
    }

    #[test]
    fn sigue_el_objetivo_y_se_adapta() {
        let target = 6_000_000.0;
        let mut rc = RateControl::new(target as u64, 60, 30, (18, 51));
        // Una escena cualquiera: tras el arranque, el caudal queda cerca.
        run(&mut rc, 4e6, 120, 60);
        let steady = run(&mut rc, 4e6, 600, 60);
        assert!((steady / target - 1.0).abs() < 0.08, "{steady}");

        // La escena se complica el cuádruple: baja la calidad y vuelve al objetivo.
        // Lo gastado de más durante el cambio se devuelve enseguida; se
        // mide cuando ya está saldado.
        let before = rc.quality();
        run(&mut rc, 16e6, 600, 60);
        let busy = run(&mut rc, 16e6, 600, 60);
        assert!(rc.quality() > before + 8, "{} -> {}", before, rc.quality());
        assert!((busy / target - 1.0).abs() < 0.08, "{busy}");

        // La red empeora: con la mitad de objetivo, la mitad de caudal.
        rc.set_bitrate(3_000_000);
        run(&mut rc, 16e6, 600, 60);
        let half = run(&mut rc, 16e6, 600, 60);
        assert!((half / 3_000_000.0 - 1.0).abs() < 0.08, "{half}");
    }

    #[test]
    fn no_sale_de_su_rango() {
        let mut rc = RateControl::new(100_000, 60, 30, (20, 40));
        // Imposible de cumplir: se queda en la peor calidad permitida.
        run(&mut rc, 64e6, 300, 60);
        assert_eq!(rc.quality(), 40);
        // De sobra: se queda en la mejor.
        rc.set_bitrate(500_000_000);
        run(&mut rc, 1e5, 300, 60);
        assert_eq!(rc.quality(), 20);
    }
}
