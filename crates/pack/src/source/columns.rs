use tapetiles_core::Side;

use super::time::{TimeUnit, to_nanos};
use super::{RawTrade, whole_number};

/// Which columns of a file hold what.
#[derive(Debug, Clone)]
pub struct ColumnMap {
    pub time: String,
    pub price: String,
    pub qty: String,
    /// Without it, every trade's side is unknown.
    pub side: Option<String>,
    /// Without it, the dataset has no ids.
    pub id: Option<String>,
    pub time_unit: TimeUnit,
    pub side_words: SideWords,
}

impl Default for ColumnMap {
    fn default() -> Self {
        Self {
            time: "time".to_owned(),
            price: "price".to_owned(),
            qty: "qty".to_owned(),
            side: None,
            id: None,
            time_unit: TimeUnit::Auto,
            side_words: SideWords::default(),
        }
    }
}

/// How the side column names the aggressor. Upper and lower case are the same.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SideWords {
    pub buy: Vec<String>,
    pub sell: Vec<String>,
    /// Words for "the source does not say". An empty cell is one of them by default.
    pub unknown: Vec<String>,
}

impl Default for SideWords {
    fn default() -> Self {
        let words = |list: [&str; 2]| list.map(str::to_owned).to_vec();
        Self {
            buy: words(["buy", "b"]),
            sell: words(["sell", "s"]),
            unknown: words(["", "unknown"]),
        }
    }
}

impl SideWords {
    fn side(&self, word: &str) -> Result<Side, String> {
        let has = |words: &[String]| words.iter().any(|known| known.eq_ignore_ascii_case(word));
        match (has(&self.buy), has(&self.sell), has(&self.unknown)) {
            (true, false, false) => Ok(Side::Buy),
            (false, true, false) => Ok(Side::Sell),
            (false, false, true) => Ok(Side::Unknown),
            (false, false, false) if is_order_side(word) => Err(format!(
                "side {word:?} is ambiguous: it can mean the aggressor or the order that was hit; \
                     say which words mean buy and sell"
            )),
            (false, false, false) => Err(format!(
                "side {word:?} is not a known word for buy, sell or unknown"
            )),
            _ => Err(format!("side {word:?} is listed for more than one side")),
        }
    }
}

fn is_order_side(word: &str) -> bool {
    word.eq_ignore_ascii_case("bid") || word.eq_ignore_ascii_case("ask")
}

/// One value for each mapped column.
#[derive(Clone, Copy)]
pub(super) struct Mapped<T> {
    pub time: T,
    pub price: T,
    pub qty: T,
    pub side: Option<T>,
    pub id: Option<T>,
}

impl<T> Mapped<T> {
    pub fn map<'a, U>(&'a self, mut map: impl FnMut(&'a T) -> U) -> Mapped<U> {
        Mapped {
            time: map(&self.time),
            price: map(&self.price),
            qty: map(&self.qty),
            side: self.side.as_ref().map(&mut map),
            id: self.id.as_ref().map(&mut map),
        }
    }

    pub fn try_map<U, E>(self, mut map: impl FnMut(T) -> Result<U, E>) -> Result<Mapped<U>, E> {
        Ok(Mapped {
            time: map(self.time)?,
            price: map(self.price)?,
            qty: map(self.qty)?,
            side: self.side.map(&mut map).transpose()?,
            id: self.id.map(&mut map).transpose()?,
        })
    }
}

impl ColumnMap {
    pub(super) fn names(&self) -> Mapped<&str> {
        Mapped {
            time: &self.time,
            price: &self.price,
            qty: &self.qty,
            side: self.side.as_deref(),
            id: self.id.as_deref(),
        }
    }

    /// Finds each mapped column among a file's column names.
    pub(super) fn locate(&self, present: &[&str]) -> Result<Mapped<usize>, String> {
        self.names().try_map(|wanted| {
            let mut found = (0..).zip(present).filter(|(_, name)| **name == wanted);
            match (found.next(), found.next()) {
                (Some((index, _)), None) => Ok(index),
                (Some(_), Some(_)) => Err(format!("has more than one column named {wanted:?}")),
                (None, _) => Err(format!(
                    "has no column named {wanted:?}; its columns are {}",
                    present.join(", ")
                )),
            }
        })
    }

    pub(super) fn trade<'a>(
        &self,
        cells: &Mapped<&'a str>,
        time_unit: TimeUnit,
    ) -> Result<RawTrade<'a>, String> {
        Ok(RawTrade {
            nanos: to_nanos(cells.time, time_unit)?,
            price: cells.price,
            qty: cells.qty,
            side: match cells.side {
                Some(word) => self.side_words.side(word)?,
                None => Side::Unknown,
            },
            id: cells.id.map(parse_id).transpose()?,
        })
    }
}

pub(super) fn parse_id(text: &str) -> Result<i64, String> {
    whole_number(text).ok_or_else(|| {
        format!("id {text:?} is not valid; ids must be whole numbers of 0 or greater below 2^63")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn side_words_ignore_case_and_refuse_guesses() {
        let words = SideWords::default();
        for (word, side) in [
            ("BUY", Side::Buy),
            ("b", Side::Buy),
            ("Sell", Side::Sell),
            ("S", Side::Sell),
            ("", Side::Unknown),
            ("unknown", Side::Unknown),
        ] {
            assert_eq!(words.side(word), Ok(side), "{word:?}");
        }
        for word in ["bid", "ASK"] {
            assert!(
                words.side(word).unwrap_err().contains("ambiguous"),
                "{word}"
            );
        }
        assert!(words.side("long").unwrap_err().contains("not a known word"));
    }

    #[test]
    fn side_words_can_be_replaced() {
        let words = SideWords {
            buy: vec!["ask".into(), "1".into()],
            sell: vec!["bid".into(), "1".into()],
            ..SideWords::default()
        };
        assert_eq!(words.side("ask"), Ok(Side::Buy));
        assert_eq!(words.side("bid"), Ok(Side::Sell));
        assert!(words.side("1").unwrap_err().contains("more than one side"));
        assert!(words.side("buy").is_err());
    }

    #[test]
    fn columns_must_exist_exactly_once() {
        let map = ColumnMap {
            id: Some("id".into()),
            ..ColumnMap::default()
        };
        let found = map.locate(&["id", "qty", "x", "price", "time"]).unwrap();
        assert_eq!((found.time, found.price, found.qty), (4, 3, 1));
        assert_eq!((found.side, found.id), (None, Some(0)));
        let missing = map.locate(&["id", "qty", "time"]).err().unwrap();
        assert!(
            missing.contains("\"price\"") && missing.contains("id, qty, time"),
            "{missing}"
        );
        let twice = map
            .locate(&["id", "price", "qty", "time", "price"])
            .err()
            .unwrap();
        assert!(twice.contains("more than one"), "{twice}");
    }
}
