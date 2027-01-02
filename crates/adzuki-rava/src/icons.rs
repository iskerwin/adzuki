//! The pictures and Chinese names of categories and accounts ([`adzuki_view::icons`]), which `static/icons.svg` draws.

pub use adzuki_view::icons::*;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_picture_is_drawn_and_no_name_is_twice() {
        let all = include_str!("../static/icons.svg");
        for (i, (k, icon, _)) in KNOWN.iter().enumerate() {
            assert!(all.contains(&format!("id=\"i-{icon}\"")), "{icon}");
            assert!(!KNOWN[..i].iter().any(|(o, ..)| o == k), "{k}");
        }
    }

    #[test]
    fn every_symbol_is_drawn() {
        let all = include_str!("../static/icons.svg");
        for (s, icon) in SYMBOLS {
            assert!(all.contains(&format!("id=\"i-{icon}\"")), "{s}");
        }
        assert_eq!(of_symbol("cart.fill"), Some("shopping-cart"));
        assert_eq!(of_symbol("cart.new"), None);
    }

    #[test]
    fn the_last_part_known_decides() {
        assert_eq!(picture("Expenses:Transport:Fuel", "x"), "fuel");
        assert_eq!(picture("Expenses:Transport:Zzz", "x"), "bus");
        assert_eq!(picture("Expenses:Zzz", "x"), "x");
    }
}
