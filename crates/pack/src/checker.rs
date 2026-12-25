use tapetiles_core::Trade;
use tapetiles_core::decimal;

use crate::schema::Decimals;
use crate::source::RawTrade;

const NANOS_PER_MICRO: i64 = 1_000;

/// Turns raw trades into exact ones and refuses input that breaks the layout's rules.
pub(crate) struct Checker {
    decimals: Decimals,
    has_ids: bool,
    shorten_times: bool,
    previous: Option<(i64, Option<i64>)>,
    pub notes: Notes,
}

/// Things worth telling the user that are not errors.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Notes {
    pub id_jumps: u64,
    pub ids_skipped: u64,
    pub unknown_sides: u64,
    pub shortened_times: u64,
}

impl Checker {
    pub const fn new(decimals: Decimals, has_ids: bool, shorten_times: bool) -> Self {
        Self {
            decimals,
            has_ids,
            shorten_times,
            previous: None,
            notes: Notes {
                id_jumps: 0,
                ids_skipped: 0,
                unknown_sides: 0,
                shortened_times: 0,
            },
        }
    }

    pub fn check(&mut self, raw: &RawTrade<'_>) -> Result<Trade, String> {
        let parse = |what: &str, text: &str, decimals| {
            decimal::parse(text, decimals).map_err(|error| format!("{what} {text:?}: {error}"))
        };
        let trade = Trade {
            ts: raw.nanos.div_euclid(NANOS_PER_MICRO),
            price: parse("price", raw.price, self.decimals.price)?,
            qty: parse("quantity", raw.qty, self.decimals.qty)?,
            side: raw.side,
            id: raw.id,
        };
        trade.validate().map_err(|error| error.to_string())?;
        let is_shortened = raw.nanos % NANOS_PER_MICRO != 0;
        if is_shortened && !self.shorten_times {
            return Err(format!(
                "time {} ns is finer than a microsecond, the finest a dataset stores; \
                 add --shorten-times to cut such times",
                raw.nanos
            ));
        }
        if raw.id.is_some() != self.has_ids {
            return Err("some trades have an id and others do not".into());
        }
        if let Some((nanos, id)) = self.previous {
            if raw.nanos < nanos {
                return Err(format!(
                    "time goes back from {nanos} to {} nanoseconds; trades must be in time order",
                    raw.nanos
                ));
            }
            if let (Some(previous), Some(next)) = (id, raw.id) {
                self.check_id(previous, next)?;
            }
        }
        self.previous = Some((raw.nanos, raw.id));
        self.notes.unknown_sides += u64::from(raw.side == tapetiles_core::Side::Unknown);
        self.notes.shortened_times += u64::from(is_shortened);
        Ok(trade)
    }

    fn check_id(&mut self, previous: i64, next: i64) -> Result<(), String> {
        if next == previous {
            return Err(format!("id {next} appears twice"));
        }
        if next < previous {
            return Err(format!(
                "id {next} comes after {previous}; ids must increase"
            ));
        }
        let skipped = next.abs_diff(previous) - 1;
        self.notes.id_jumps += u64::from(skipped > 0);
        self.notes.ids_skipped = self.notes.ids_skipped.saturating_add(skipped);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use tapetiles_core::Side;

    use super::*;

    fn raw(nanos: i64, id: Option<i64>) -> RawTrade<'static> {
        RawTrade {
            nanos,
            price: "1.50",
            qty: "2",
            side: Side::Buy,
            id,
        }
    }

    fn checker(has_ids: bool) -> Checker {
        Checker::new(Decimals { price: 1, qty: 0 }, has_ids, true)
    }

    #[test]
    fn converts_exactly() {
        let trade = checker(true).check(&raw(1_234_567, Some(7))).unwrap();
        let expected = Trade {
            ts: 1_234,
            price: 15,
            qty: 2,
            side: Side::Buy,
            id: Some(7),
        };
        assert_eq!(trade, expected);
    }

    #[test]
    fn time_may_stand_still_but_not_go_back() {
        let mut checker = checker(false);
        checker.check(&raw(5_999, None)).unwrap();
        checker.check(&raw(5_999, None)).unwrap();
        // Still the same microsecond, but the source itself is out of order.
        assert!(
            checker
                .check(&raw(5_998, None))
                .unwrap_err()
                .contains("time goes back")
        );
    }

    #[test]
    fn ids_must_increase_and_jumps_are_counted() {
        let mut checker = checker(true);
        for id in [1, 2, 5, 6, 10] {
            checker.check(&raw(0, Some(id))).unwrap();
        }
        assert_eq!((checker.notes.id_jumps, checker.notes.ids_skipped), (2, 5));
        assert!(
            checker
                .check(&raw(0, Some(10)))
                .unwrap_err()
                .contains("twice")
        );
        assert!(
            checker
                .check(&raw(0, Some(9)))
                .unwrap_err()
                .contains("must increase")
        );
        assert!(checker.check(&raw(0, None)).is_err());
    }

    #[test]
    fn values_outside_the_limits_are_refused() {
        let mut checker = checker(false);
        let base = raw(0, None);
        for (bad, reason) in [
            (RawTrade { price: "0", ..base }, "greater than 0"),
            (
                RawTrade {
                    price: "-1",
                    ..base
                },
                "greater than 0",
            ),
            (
                RawTrade {
                    price: "1.55",
                    ..base
                },
                "needs 2 decimals",
            ),
            (
                RawTrade {
                    price: "100000000000000000",
                    ..base
                },
                "too large",
            ),
            (
                RawTrade {
                    price: "1e5",
                    ..base
                },
                "not a plain decimal",
            ),
            (RawTrade { qty: "-1", ..base }, "0 or greater"),
            (RawTrade { qty: "", ..base }, "not a plain decimal"),
            (
                RawTrade {
                    id: Some(-1),
                    ..base
                },
                "0 or greater",
            ),
            (RawTrade { nanos: -1, ..base }, "outside"),
            (
                RawTrade {
                    nanos: i64::MAX,
                    ..base
                },
                "outside",
            ),
        ] {
            let error = checker.check(&bad).unwrap_err();
            assert!(error.contains(reason), "{error}");
        }
    }

    #[test]
    fn times_finer_than_a_microsecond_need_permission() {
        let mut strict = Checker::new(Decimals { price: 1, qty: 0 }, false, false);
        assert_eq!(strict.check(&raw(1_000, None)).unwrap().ts, 1);
        let error = strict.check(&raw(1_999, None)).unwrap_err();
        assert!(error.contains("--shorten-times"), "{error}");

        let mut checker = checker(false);
        assert_eq!(checker.check(&raw(1_000, None)).unwrap().ts, 1);
        assert_eq!(checker.check(&raw(1_999, None)).unwrap().ts, 1);
        assert_eq!(checker.notes.shortened_times, 1);
    }
}
