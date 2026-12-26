// Beancount's tokens for tree-sitter: a port of adzuki's lexer
// (crates/adzuki-syntax/src/lexer.rs), which is Beancount's flex lexer. Every
// token comes from here, whatever the parser expects, so the tokens are the
// same wherever the text is; a token the parser doesn't expect is an error,
// as it is for Beancount's parser.
//
// Flex takes the longest match, counting a rule's trailing context, and the
// earlier rule on a tie. Each branch below follows the rules that can start
// with its first character. The lexer only goes forward, so a token's end is
// marked each time a longer candidate matches, and the last mark is the
// token's end.

#include "tree_sitter/parser.h"

#include <stdbool.h>
#include <stdint.h>
#include <string.h>

// the order of grammar.js's `externals`
enum Token {
  WHITESPACE,
  COMMENT,
  IGNORED_LINE,
  EOL,
  INDENT,
  DATE,
  NUMBER,
  STRING,
  ACCOUNT,
  CURRENCY,
  CAPITAL,
  KEY,
  BOOL,
  NULL_,
  TAG,
  LINK,
  TXN,
  BALANCE,
  OPEN,
  CLOSE,
  COMMODITY,
  PAD,
  EVENT,
  QUERY,
  CUSTOM,
  PRICE,
  NOTE,
  DOCUMENT,
  PUSHTAG,
  POPTAG,
  PUSHMETA,
  POPMETA,
  OPTION,
  PLUGIN,
  INCLUDE,
  PIPE,
  ATAT,
  AT,
  LCURLCURL,
  RCURLCURL,
  LCURL,
  RCURL,
  COMMA,
  TILDE,
  PLUS,
  MINUS,
  SLASH,
  LPAREN,
  RPAREN,
  HASH,
  ASTERISK,
  COLON,
  FLAG,
  ERROR,
  END_OF_FILE,
  // valid only while the parser recovers from an error, when every token is
  RECOVERING,
};

static const struct {
  const char *word;
  enum Token token;
} KEYWORDS[] = {
    {"txn", TXN},           {"balance", BALANCE},   {"open", OPEN},       {"close", CLOSE},
    {"commodity", COMMODITY}, {"pad", PAD},         {"event", EVENT},     {"query", QUERY},
    {"custom", CUSTOM},     {"price", PRICE},       {"note", NOTE},       {"document", DOCUMENT},
    {"pushtag", PUSHTAG},   {"poptag", POPTAG},     {"pushmeta", PUSHMETA}, {"popmeta", POPMETA},
    {"option", OPTION},     {"plugin", PLUGIN},     {"include", INCLUDE},
};

void *tree_sitter_beancount_external_scanner_create(void) { return NULL; }
void tree_sitter_beancount_external_scanner_destroy(void *payload) { (void)payload; }
unsigned tree_sitter_beancount_external_scanner_serialize(void *payload, char *buffer) {
  (void)payload;
  (void)buffer;
  return 0;
}
void tree_sitter_beancount_external_scanner_deserialize(void *payload, const char *buffer,
                                                        unsigned length) {
  (void)payload;
  (void)buffer;
  (void)length;
}

// the next character, or -1 at the end
static int32_t peek(TSLexer *l) { return l->eof(l) ? -1 : l->lookahead; }
static void next(TSLexer *l) { l->advance(l, false); }

static bool is_digit(int32_t c) { return c >= '0' && c <= '9'; }
static bool is_upper(int32_t c) { return c >= 'A' && c <= 'Z'; }
static bool is_lower(int32_t c) { return c >= 'a' && c <= 'z'; }
static bool is_alnum(int32_t c) { return is_digit(c) || is_upper(c) || is_lower(c); }
static bool is_space(int32_t c) { return c == ' ' || c == '\t' || c == '\r' || c == '\n'; }
static bool is_currency_char(int32_t c) {
  return is_upper(c) || is_digit(c) || c == '\'' || c == '.' || c == '_' || c == '-';
}
static bool is_tag_char(int32_t c) {
  return is_alnum(c) || c == '-' || c == '_' || c == '/' || c == '.';
}
// in an account's component, after its first character
static bool is_name_char(int32_t c) { return is_alnum(c) || c == '-' || c >= 0x80; }
static bool is_component_start(int32_t c) { return is_upper(c) || is_digit(c) || c >= 0x80; }

static bool token(TSLexer *l, enum Token t) {
  l->result_symbol = t;
  return true;
}

static bool mark(TSLexer *l, enum Token t) {
  l->mark_end(l);
  return token(l, t);
}

// Flex's default rule: what no rule matches, to the next space, tab, `\r` or
// newline. Nothing that came before passed one.
static bool error(TSLexer *l) {
  while (peek(l) != -1 && !is_space(peek(l))) next(l);
  return mark(l, ERROR);
}

// to the end of the line, without the newline
static void rest_of_line(TSLexer *l) {
  while (peek(l) != -1 && peek(l) != '\n') next(l);
}

static int days_in(long year, long month) {
  switch (month) {
    case 1: case 3: case 5: case 7: case 8: case 10: case 12: return 31;
    case 4: case 6: case 9: case 11: return 30;
    case 2: return (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 ? 29 : 28;
    default: return 0;
  }
}

// digits as a number, or -1 past what any part of a date can hold
static long digits(TSLexer *l, int *count) {
  long v = 0;
  *count = 0;
  while (is_digit(peek(l))) {
    if (v >= 0) v = v > 100000000L ? -1 : v * 10 + (peek(l) - '0');
    (*count)++;
    next(l);
  }
  return v;
}

// a date (`[0-9]{4,}[-/][0-9]+[-/][0-9]+`) or a number
// (`([0-9]+|[0-9][0-9,]+[0-9])(\.[0-9]*)?`), which starts at a digit
static bool date_or_number(TSLexer *l) {
  int n;
  long year = digits(l, &n);
  l->mark_end(l);
  int32_t c = peek(l);
  if (n >= 4 && (c == '-' || c == '/')) {
    next(l);
    int m;
    long month = digits(l, &m);
    c = peek(l);
    if (m > 0 && (c == '-' || c == '/')) {
      next(l);
      int d;
      long day = digits(l, &d);
      if (d > 0) {
        l->mark_end(l);
        bool real = year >= 1 && year <= 9999 && month >= 1 && day >= 1 &&
                    day <= days_in(year, month);
        return token(l, real ? DATE : ERROR);
      }
    }
    return token(l, NUMBER);  // the year alone
  }
  // thousands separators: the first group of one to three digits, then groups of three
  bool grouped = true;
  bool commas = false;
  int group = n;
  int pending = 0;  // commas since the last digit
  while (peek(l) == ',' || is_digit(peek(l))) {
    if (peek(l) == ',') {
      pending++;
    } else {
      if (pending > 0) {
        bool first = !commas;
        if (pending > 1 || (first ? group < 1 || group > 3 : group != 3)) grouped = false;
        commas = true;
        group = 0;
        pending = 0;
      }
      group++;
    }
    next(l);
    if (pending == 0) l->mark_end(l);
  }
  if (commas && group != 3) grouped = false;
  if (pending == 0 && peek(l) == '.') {
    next(l);
    while (is_digit(peek(l))) next(l);
    l->mark_end(l);
  }
  return token(l, grouped ? NUMBER : ERROR);
}

// `"([^\\"]|\\.)*"`, where `.` is anything but a newline; unterminated, an error
static bool string(TSLexer *l) {
  next(l);
  bool error_marked = false;
  for (;;) {
    int32_t c = peek(l);
    if (c == -1) break;
    if (!error_marked && is_space(c)) {
      l->mark_end(l);
      error_marked = true;
    }
    if (c == '"') {
      next(l);
      return mark(l, STRING);
    }
    next(l);
    if (c == '\\') {
      c = peek(l);
      if (c == -1 || c == '\n') break;
      if (!error_marked && is_space(c)) {
        l->mark_end(l);
        error_marked = true;
      }
      next(l);
    }
  }
  if (!error_marked) l->mark_end(l);
  return token(l, ERROR);
}

// from an upper-case or non-ASCII character: a flag-or-currency capital, a
// currency (`[A-Z][A-Z0-9'._-]*[A-Z0-9]`), `TRUE`, `FALSE`, `NULL`, or an
// account (a name, then `:` and a component, one or more times)
static bool capital_currency_account(TSLexer *l) {
  int32_t first = peek(l);
  bool upper = is_upper(first);
  next(l);
  int32_t c = peek(l);
  if (upper && (c == ' ' || c == '\t' || c == '\n')) return mark(l, CAPITAL);

  char text[6] = {(char)first};
  int length = 1;
  bool currency = upper;  // the currency's characters so far
  bool account = true;    // the account's first name so far
  enum Token found = ERROR;
  for (;;) {
    c = peek(l);
    bool more_currency = currency && is_currency_char(c);
    bool more_account = account && is_name_char(c);
    if (!more_currency && !more_account) break;
    currency = more_currency;
    account = more_account;
    next(l);
    if (length < 5) text[length] = (char)c;
    length++;
    if (currency && (is_upper(c) || is_digit(c))) {
      l->mark_end(l);
      found = CURRENCY;
      // the same text as `TRUE`, `FALSE` or `NULL`: flex's earlier rule
      if ((length == 4 && (memcmp(text, "TRUE", 4) == 0 || memcmp(text, "NULL", 4) == 0)) ||
          (length == 5 && memcmp(text, "FALSE", 5) == 0)) {
        found = text[0] == 'N' ? NULL_ : BOOL;
      }
    }
  }
  if (account) {
    while (peek(l) == ':') {
      next(l);
      if (!is_component_start(peek(l))) break;
      next(l);
      while (is_name_char(peek(l))) next(l);
      l->mark_end(l);
      found = ACCOUNT;
    }
  }
  if (found == ERROR) return error(l);
  return token(l, found);
}

// from a lower-case letter: a keyword, or a metadata key (two or more of
// `[a-zA-Z0-9_-]`, then a `:` that isn't part of it)
static bool keyword_or_key(TSLexer *l) {
  char text[10];
  int length = 0;
  enum Token found = ERROR;
  while (is_alnum(peek(l)) || peek(l) == '-' || peek(l) == '_') {
    int32_t c = peek(l);
    next(l);
    if (length < 9) text[length] = (char)c;
    length++;
    if (length <= 9) {
      for (size_t k = 0; k < sizeof KEYWORDS / sizeof KEYWORDS[0]; k++) {
        if (strlen(KEYWORDS[k].word) == (size_t)length &&
            memcmp(KEYWORDS[k].word, text, length) == 0) {
          l->mark_end(l);
          found = KEYWORDS[k].token;
        }
      }
    }
  }
  if (length >= 2 && peek(l) == ':') return mark(l, KEY);
  if (found == ERROR) return error(l);
  return token(l, found);
}

bool tree_sitter_beancount_external_scanner_scan(void *payload, TSLexer *l, const bool *valid) {
  (void)payload;
  int32_t c = peek(l);
  if (c == -1) {
    // `eol` is `EOL` or the end of the file
    if (valid[END_OF_FILE] && !valid[RECOVERING]) return mark(l, END_OF_FILE);
    return false;
  }
  bool line_start = l->get_column(l) == 0;

  if (c == '\n') {
    next(l);
    return mark(l, EOL);
  }
  if (c == ' ' || c == '\t' || c == '\r') {
    if (line_start && c != '\r') {
      while (peek(l) == ' ' || peek(l) == '\t') next(l);
      if (peek(l) != -1 && !is_space(peek(l))) return mark(l, INDENT);
    }
    while (peek(l) == ' ' || peek(l) == '\t' || peek(l) == '\r') next(l);
    return mark(l, WHITESPACE);
  }
  if (c == ';') {
    rest_of_line(l);
    return mark(l, COMMENT);
  }
  if (c == '"') return string(l);
  if (is_digit(c)) return date_or_number(l);
  if (is_upper(c) || c >= 0x80) return capital_currency_account(l);
  if (is_lower(c)) return keyword_or_key(l);
  if (c == '#' || c == '^') {
    next(l);
    if (is_tag_char(peek(l))) {
      while (is_tag_char(peek(l))) next(l);
      return mark(l, c == '#' ? TAG : LINK);
    }
    if (c == '^') return error(l);
    l->mark_end(l);
    if (line_start && peek(l) != -1 && peek(l) != '\n') {
      rest_of_line(l);
      return mark(l, IGNORED_LINE);
    }
    return token(l, HASH);
  }
  if (c == '/') {
    // `/` or a currency that starts with one: to its last letter or digit after a letter
    next(l);
    l->mark_end(l);
    enum Token found = SLASH;
    bool letter = false;
    while (is_currency_char(peek(l))) {
      int32_t d = peek(l);
      next(l);
      letter = letter || is_upper(d);
      if (letter && (is_upper(d) || is_digit(d))) {
        l->mark_end(l);
        found = CURRENCY;
      }
    }
    return token(l, found);
  }

  enum Token punct;
  switch (c) {
    case '*': punct = ASTERISK; break;
    case ':': punct = COLON; break;
    case '!': case '&': case '?': case '%': punct = FLAG; break;
    case '|': punct = PIPE; break;
    case ',': punct = COMMA; break;
    case '~': punct = TILDE; break;
    case '+': punct = PLUS; break;
    case '-': punct = MINUS; break;
    case '(': punct = LPAREN; break;
    case ')': punct = RPAREN; break;
    case '@': case '{': case '}': {
      next(l);
      if (peek(l) == c) {
        next(l);
        return mark(l, c == '@' ? ATAT : c == '{' ? LCURLCURL : RCURLCURL);
      }
      return mark(l, c == '@' ? AT : c == '{' ? LCURL : RCURL);
    }
    default: return error(l);
  }
  next(l);
  l->mark_end(l);
  // an org-mode heading and the like: `*`, `:`, `#` or a flag at a line's start, then more
  if ((punct == ASTERISK || punct == COLON || punct == FLAG) && line_start && peek(l) != -1 &&
      peek(l) != '\n') {
    rest_of_line(l);
    return mark(l, IGNORED_LINE);
  }
  return token(l, punct);
}
