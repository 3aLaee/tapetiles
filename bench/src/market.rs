use std::fmt::Write as _;
use std::path::PathBuf;

use tapetiles_core::Side;
use tapetiles_pack::{Position, RawTrade, Result, TradeSource, Visitor};

pub const PRICE_DECIMALS: u8 = 2;
pub const QTY_DECIMALS: u8 = 5;

/// 2024-01-01 UTC.
const START: i64 = 1_704_067_200_000_000_000;
const DAY: f64 = 86_400e9;
/// Average number of fills per order. Fills of one order share a time and a side.
const FILLS_PER_ORDER: f64 = 3.0;
const YEARLY_VOLATILITY: f64 = 0.6;

/// A random market with orders that sweep several fills, busy and quiet hours, and
/// calm and wild days. These are the properties that decide how well trades compress.
pub struct Market {
    pub trades: u64,
    pub days: u32,
    pub seed: u64,
}

impl TradeSource for Market {
    fn name(&self) -> &str {
        "Synthetic trades"
    }

    fn files(&self) -> &[PathBuf] {
        &[]
    }

    fn has_ids(&self) -> bool {
        true
    }

    fn read(&self, visit: &mut Visitor<'_>) -> Result<()> {
        let mut random = Random::new(self.seed);
        let orders = self.trades as f64 / FILLS_PER_ORDER;
        let mean_gap = f64::from(self.days) * DAY / orders;
        let step = YEARLY_VOLATILITY * (mean_gap / (365.0 * DAY)).sqrt();

        let (mut nanos, mut price) = (START, 60_000.0_f64);
        let (mut mood, mut mood_day) = (1.0, 0);
        let (mut price_text, mut qty_text) = (String::new(), String::new());
        let mut done = 0;
        while done < self.trades {
            let day = nanos / DAY as i64;
            if day != mood_day {
                (mood, mood_day) = ((0.5 * random.normal()).exp(), day);
            }
            let hour = (nanos as f64 % DAY) / DAY;
            let activity = mood * (1.0 + 0.6 * (std::f64::consts::TAU * hour).sin());
            // The packer keeps microseconds and refuses finer times.
            nanos += (random.exponential() * mean_gap / activity / 1_000.0) as i64 * 1_000;
            price *= (step * mood * random.normal()).exp();

            let side = if random.uniform() < 0.5 {
                Side::Buy
            } else {
                Side::Sell
            };
            let direction = if side == Side::Buy { 1 } else { -1 };
            let mut ticks = (price * 100.0) as i64;
            while done < self.trades {
                write_scaled(&mut price_text, ticks, PRICE_DECIMALS);
                let qty = (2_000.0 * (1.6 * random.normal()).exp()) as i64 + 1;
                write_scaled(&mut qty_text, qty, QTY_DECIMALS);
                let position = Position {
                    file: "synthetic",
                    row: done + 1,
                };
                let id = Some(done as i64 + 1);
                visit(
                    position,
                    RawTrade {
                        nanos,
                        price: &price_text,
                        qty: &qty_text,
                        side,
                        id,
                    },
                )?;
                done += 1;
                if random.uniform() < 1.0 / FILLS_PER_ORDER {
                    break;
                }
                ticks += direction * i64::from(random.uniform() < 0.4);
            }
        }
        Ok(())
    }
}

fn write_scaled(text: &mut String, value: i64, decimals: u8) {
    let unit = 10_i64.pow(u32::from(decimals));
    text.clear();
    write!(
        text,
        "{}.{:0width$}",
        value / unit,
        value % unit,
        width = usize::from(decimals)
    )
    .expect("writing to a string cannot fail");
}

/// xorshift64*, which is fast and gives the same market on every machine.
struct Random(u64);

impl Random {
    fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    /// In 0..1, never exactly 0.
    fn uniform(&mut self) -> f64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        let bits = self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11;
        (bits as f64 + 0.5) / (1_u64 << 53) as f64
    }

    fn exponential(&mut self) -> f64 {
        -self.uniform().ln()
    }

    fn normal(&mut self) -> f64 {
        (-2.0 * self.uniform().ln()).sqrt() * (std::f64::consts::TAU * self.uniform()).cos()
    }
}
