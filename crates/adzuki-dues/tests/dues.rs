//! Names of loan accounts. (The sums, and what is written, are checked by `oracle/dues_diff.py`.)

use adzuki_dues::claims::can_be;
use adzuki_dues::people::part_of;

#[test]
fn a_name_as_an_account() {
    assert_eq!(part_of("wang wu"), Some("WangWu".to_owned()));
    assert_eq!(part_of("O'Neil 2"), Some("ONeil2".to_owned()));
    assert_eq!(part_of("五姨"), None);
    assert_eq!(part_of("- "), None);
}

#[test]
fn links_of_claims() {
    assert!(can_be("reimburse-20260101") && can_be("float-a/b_c.d"));
    assert!(!can_be("trip") && !can_be("reimburse 1") && !can_be("reimburse-一"));
}
