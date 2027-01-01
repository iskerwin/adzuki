//! What a category or an account is shown with: a picture from `static/icons.svg`, and a Chinese name for the common
//! English ones. Both go by the parts of the account's name, the last one known deciding.

/// The last part, its picture, and its name in Chinese.
const KNOWN: &[(&str, &str, &str)] = &[
    ("food", "utensils", "餐饮"),
    ("dining", "utensils", "堂食"),
    ("restaurant", "utensils", "餐厅"),
    ("restaurants", "utensils", "餐厅"),
    ("breakfast", "coffee", "早餐"),
    ("lunch", "utensils", "午餐"),
    ("dinner", "utensils", "晚餐"),
    ("coffee", "coffee", "咖啡"),
    ("drinks", "cup-soda", "饮料"),
    ("alcohol", "wine", "酒"),
    ("snacks", "cake", "零食"),
    ("takeaway", "package", "外卖"),
    ("groceries", "shopping-cart", "买菜"),
    ("grocery", "shopping-cart", "买菜"),
    ("shopping", "shopping-bag", "购物"),
    ("clothes", "shirt", "衣服"),
    ("clothing", "shirt", "衣服"),
    ("electronics", "monitor", "电子产品"),
    ("household", "shopping-basket", "日用品"),
    ("home", "house", "居家"),
    ("housing", "house", "住房"),
    ("rent", "key", "房租"),
    ("mortgage", "key", "房贷"),
    ("furniture", "sofa", "家具"),
    ("repair", "hammer", "维修"),
    ("repairs", "hammer", "维修"),
    ("utilities", "zap", "水电燃气"),
    ("electricity", "zap", "电费"),
    ("power", "zap", "电费"),
    ("water", "droplet", "水费"),
    ("gas", "flame", "燃气"),
    ("transport", "bus", "交通"),
    ("transportation", "bus", "交通"),
    ("transit", "bus", "交通"),
    ("bus", "bus", "公交"),
    ("metro", "tram-front", "地铁"),
    ("train", "tram-front", "火车"),
    ("taxi", "car", "打车"),
    ("car", "car", "汽车"),
    ("vehicle", "car", "汽车"),
    ("fuel", "fuel", "加油"),
    ("parking", "square-parking", "停车"),
    ("tolls", "route", "过路费"),
    ("bike", "bike", "骑行"),
    ("shipping", "package", "快递"),
    ("travel", "plane", "旅行"),
    ("flights", "plane", "机票"),
    ("hotel", "bed-double", "酒店"),
    ("hotels", "bed-double", "酒店"),
    ("health", "briefcase-medical", "医疗"),
    ("healthcare", "briefcase-medical", "医疗"),
    ("medical", "stethoscope", "医疗"),
    ("pharmacy", "pill", "药品"),
    ("insurance", "shield", "保险"),
    ("sports", "volleyball", "运动"),
    ("fitness", "dumbbell", "健身"),
    ("beauty", "scissors", "美容美发"),
    ("personal", "sparkles", "个人护理"),
    ("education", "graduation-cap", "教育"),
    ("books", "book", "图书"),
    ("fun", "gamepad-2", "娱乐"),
    ("entertainment", "gamepad-2", "娱乐"),
    ("games", "gamepad-2", "游戏"),
    ("movies", "film", "电影"),
    ("music", "music", "音乐"),
    ("phone", "smartphone", "话费"),
    ("internet", "wifi", "宽带"),
    ("communication", "radio-tower", "通讯"),
    ("digital", "app-window", "数字服务"),
    ("software", "app-window", "软件"),
    ("subscription", "app-window", "订阅"),
    ("subscriptions", "app-window", "订阅"),
    ("cloud", "cloud", "云服务"),
    ("gifts", "gift", "礼物"),
    ("gift", "gift", "礼物"),
    ("charity", "heart", "捐赠"),
    ("donations", "heart", "捐赠"),
    ("family", "users", "家庭"),
    ("children", "baby", "孩子"),
    ("kids", "baby", "孩子"),
    ("pets", "paw-print", "宠物"),
    ("garden", "leaf", "园艺"),
    ("tobacco", "cigarette", "烟"),
    ("work", "briefcase", "工作"),
    ("office", "briefcase", "办公"),
    ("government", "landmark", "政府规费"),
    ("lifestyle", "heart", "生活"),
    ("tax", "landmark", "税"),
    ("taxes", "landmark", "税"),
    ("fee", "receipt", "手续费"),
    ("fees", "receipt", "手续费"),
    ("bank", "landmark", "银行"),
    ("crypto", "wallet-cards", "加密货币"),
    ("interest", "percent", "利息"),
    ("misc", "ellipsis", "杂项"),
    ("miscellaneous", "ellipsis", "杂项"),
    ("other", "ellipsis", "其他"),
    ("salary", "briefcase", "工资"),
    ("pay", "briefcase", "工资"),
    ("bonus", "star", "奖金"),
    ("allowance", "ticket", "津贴"),
    ("freelance", "laptop", "兼职"),
    ("investment", "chart-line", "投资"),
    ("investments", "chart-line", "投资"),
    ("dividend", "chart-pie", "分红"),
    ("dividends", "chart-pie", "分红"),
    ("gains", "chart-line", "投资收益"),
    ("refund", "recycle", "退款"),
    ("sale", "recycle", "二手出售"),
    ("rewards", "award", "返现优惠"),
    ("creditcard", "credit-card", "信用卡"),
    ("wallet", "wallet", "钱包"),
    ("ewallet", "wallet", "电子钱包"),
    ("receivable", "users", "应收"),
    ("receivables", "users", "应收"),
    ("cash", "banknote", "现金"),
    ("savings", "banknote", "储蓄"),
    ("broker", "chart-line", "证券"),
    ("brokerage", "chart-line", "证券"),
    ("loan", "users", "借款"),
];

/// The pictures to choose from, by the names the shared settings have for them (Apple's symbols), and ours of each.
pub const SYMBOLS: &[(&str, &str)] = &[
    ("fork.knife", "utensils"),
    ("cup.and.saucer", "coffee"),
    ("takeoutbag.and.cup.and.straw", "cup-soda"),
    ("wineglass", "wine"),
    ("birthday.cake", "cake"),
    ("carrot", "carrot"),
    ("cart", "shopping-cart"),
    ("basket", "shopping-basket"),
    ("bag", "shopping-bag"),
    ("tshirt", "shirt"),
    ("handbag", "handbag"),
    ("eyeglasses", "glasses"),
    ("house", "house"),
    ("key", "key"),
    ("bolt", "zap"),
    ("drop", "droplet"),
    ("flame", "flame"),
    ("sofa", "sofa"),
    ("lightbulb", "lightbulb"),
    ("hammer", "hammer"),
    ("wrench.and.screwdriver", "wrench"),
    ("paintbrush", "paintbrush"),
    ("washer", "washing-machine"),
    ("bed.double", "bed-double"),
    ("car", "car"),
    ("fuelpump", "fuel"),
    ("bus", "bus"),
    ("tram", "tram-front"),
    ("airplane", "plane"),
    ("bicycle", "bike"),
    ("road.lanes", "route"),
    ("parkingsign", "square-parking"),
    ("shippingbox", "package"),
    ("suitcase", "luggage"),
    ("map", "map"),
    ("ferry", "ship"),
    ("iphone", "smartphone"),
    ("desktopcomputer", "monitor"),
    ("laptopcomputer", "laptop"),
    ("headphones", "headphones"),
    ("gamecontroller", "gamepad-2"),
    ("tv", "tv"),
    ("app.badge", "app-window"),
    ("icloud", "cloud"),
    ("antenna.radiowaves.left.and.right", "radio-tower"),
    ("wifi", "wifi"),
    ("music.note", "music"),
    ("film", "film"),
    ("book", "book"),
    ("graduationcap", "graduation-cap"),
    ("pencil.and.ruler", "pencil-ruler"),
    ("figure.run", "footprints"),
    ("dumbbell", "dumbbell"),
    ("sportscourt", "volleyball"),
    ("cross.case", "briefcase-medical"),
    ("pills", "pill"),
    ("stethoscope", "stethoscope"),
    ("heart", "heart"),
    ("hands.sparkles", "hand-heart"),
    ("comb", "brush"),
    ("gift", "gift"),
    ("envelope", "mail"),
    ("person.2", "users"),
    ("figure.2.and.child.holdinghands", "baby"),
    ("pawprint", "paw-print"),
    ("leaf", "leaf"),
    ("creditcard", "credit-card"),
    ("banknote", "banknote"),
    ("percent", "percent"),
    ("chart.line.uptrend.xyaxis", "chart-line"),
    ("chart.pie", "chart-pie"),
    ("building.columns", "landmark"),
    ("briefcase", "briefcase"),
    ("star", "star"),
    ("ticket", "ticket"),
    ("giftcard", "wallet-cards"),
    ("yensign.circle", "japanese-yen"),
    ("dollarsign.circle", "dollar-sign"),
    ("shield", "shield"),
    ("doc.text", "file-text"),
    ("scissors", "scissors"),
    ("sparkles", "sparkles"),
    ("smoke", "cigarette"),
    ("ellipsis.circle", "ellipsis"),
];

pub fn of_symbol(name: &str) -> Option<&'static str> {
    let of = |n: &str| SYMBOLS.iter().find(|(s, _)| *s == n).map(|s| s.1);
    of(name).or_else(|| of(name.strip_suffix(".fill")?))
}

fn known(part: &str) -> Option<&'static (&'static str, &'static str, &'static str)> {
    KNOWN.iter().find(|(k, ..)| part.eq_ignore_ascii_case(k))
}

/// The picture for an account, by its last part that has one; `or` when none has.
pub fn picture(account: &str, or: &'static str) -> &'static str {
    let mut parts = account
        .split(':')
        .skip(1)
        .collect::<Vec<_>>()
        .into_iter()
        .rev();
    parts.find_map(known).map_or(or, |k| match k.0 {
        // what the state keeps for one isn't at a bank; what one pays it has its own picture
        "government" if or == "landmark" => "shield",
        _ => k.1,
    })
}

pub fn chinese(part: &str) -> Option<&'static str> {
    known(part).map(|k| k.2)
}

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
