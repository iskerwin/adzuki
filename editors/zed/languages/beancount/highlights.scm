(comment) @comment
(ignored_line) @comment

(date) @string.special
(string) @string
(number) @number
(bool) @boolean
(null) @constant.builtin
(currency) @type
(account) @variable
(key) @property
(tag) @label
(link) @label
(flag) @keyword

[
  "txn" "balance" "open" "close" "commodity" "pad" "event" "query" "custom"
  "price" "note" "document"
] @keyword

[
  "pushtag" "poptag" "pushmeta" "popmeta" "option" "plugin" "include"
] @keyword.directive

[ "@" "@@" "{" "}" "{{" "}}" "(" ")" ] @punctuation.bracket
[ "," ":" "|" ] @punctuation.delimiter
[ "+" "-" "*" "/" "~" "#" ] @operator
