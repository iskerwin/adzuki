/* Beancount's syntax as productions only, for generating adzuki's LALR(1)
 * tables (scripts/gen-parser-tables.py). Semantic actions live in
 * src/parser/actions.rs.
 *
 * Error recovery depends on the exact automaton, so the symbol order,
 * production order and precedence must stay as Beancount 3.2.3 has them;
 * scripts/check-parser-tables.sh compares the tables against its grammar.
 */

%require "3.8"
%define parse.error verbose
%locations

%token INDENT EOL PIPE ATAT AT LCURLCURL RCURLCURL LCURL RCURL COMMA TILDE
%token HASH ASTERISK SLASH COLON PLUS MINUS LPAREN RPAREN FLAG CAPITAL
%token TXN BALANCE OPEN CLOSE COMMODITY PAD EVENT PRICE NOTE DOCUMENT QUERY
%token CUSTOM PUSHTAG POPTAG PUSHMETA POPMETA OPTION INCLUDE PLUGIN
%token NONE BOOL DATE ACCOUNT CURRENCY STRING NUMBER TAG LINK KEY

%left MINUS PLUS
%left ASTERISK SLASH
%precedence NEGATIVE

%start file
%expect 8

%%

txn: TXN | FLAG | ASTERISK | HASH | CAPITAL ;

eol: EOL | YYEOF ;

number_expr:
    NUMBER
  | number_expr PLUS number_expr
  | number_expr MINUS number_expr
  | number_expr ASTERISK number_expr
  | number_expr SLASH number_expr
  | MINUS number_expr %prec NEGATIVE
  | PLUS number_expr %prec NEGATIVE
  | LPAREN number_expr RPAREN
  ;

currency: CURRENCY | CAPITAL ;

txn_strings: %empty | txn_strings STRING | txn_strings PIPE ;

tags_links: %empty | tags_links LINK | tags_links TAG ;

transaction: DATE txn txn_strings tags_links eol posting_or_kv_list ;

optflag: %empty | ASTERISK | HASH | FLAG | CAPITAL ;

price_annotation: incomplete_amount ;

account: ACCOUNT ;

posting:
    INDENT optflag account incomplete_amount cost_spec eol
  | INDENT optflag account incomplete_amount cost_spec AT price_annotation eol
  | INDENT optflag account incomplete_amount cost_spec ATAT price_annotation eol
  | INDENT optflag account eol
  ;

key_value: KEY COLON key_value_value ;

key_value_line: INDENT key_value eol ;

key_value_value:
    STRING | account | DATE | currency | TAG | BOOL | NONE | number_expr | amount | %empty ;

posting_or_kv_list:
    %empty
  | posting_or_kv_list INDENT eol
  | posting_or_kv_list INDENT tags_links eol
  | posting_or_kv_list key_value_line
  | posting_or_kv_list posting
  ;

key_value_list: %empty | key_value_list INDENT eol | key_value_list key_value_line ;

currency_list: %empty | currency | currency_list COMMA currency ;

pushtag: PUSHTAG TAG eol ;
poptag: POPTAG TAG eol ;
pushmeta: PUSHMETA key_value eol ;
popmeta: POPMETA KEY COLON eol ;

open: DATE OPEN account currency_list opt_booking eol key_value_list ;
opt_booking: STRING | %empty ;
close: DATE CLOSE account eol key_value_list ;
commodity: DATE COMMODITY currency eol key_value_list ;
pad: DATE PAD account account eol key_value_list ;
balance: DATE BALANCE account amount_tolerance eol key_value_list ;

amount: number_expr currency ;
amount_tolerance: number_expr currency | number_expr TILDE number_expr currency ;
maybe_number: number_expr | %empty ;
maybe_currency: currency | %empty ;

compound_amount:
    maybe_number currency
  | number_expr maybe_currency
  | maybe_number HASH maybe_number currency
  ;

incomplete_amount: maybe_number maybe_currency ;

cost_spec:
    LCURL cost_comp_list RCURL
  | LCURLCURL cost_comp_list RCURLCURL
  | %empty
  ;

cost_comp_list: %empty | cost_comp | cost_comp_list COMMA cost_comp ;
cost_comp: compound_amount | DATE | STRING | ASTERISK ;

price: DATE PRICE currency amount eol key_value_list ;
event: DATE EVENT STRING STRING eol key_value_list ;
query: DATE QUERY STRING STRING eol key_value_list ;
note: DATE NOTE account STRING tags_links eol key_value_list ;
filename: STRING ;
document: DATE DOCUMENT account filename tags_links eol key_value_list ;

custom_value: STRING | DATE | BOOL | amount | number_expr | account ;
custom_value_list: %empty | custom_value_list custom_value ;
custom: DATE CUSTOM STRING custom_value_list eol key_value_list ;

entry:
    transaction | balance | open | close | pad | document | note | event
  | price | commodity | query | custom
  ;

option: OPTION STRING STRING eol ;
include: INCLUDE STRING eol ;
plugin: PLUGIN STRING eol | PLUGIN STRING STRING eol ;

directive: pushtag | poptag | pushmeta | popmeta | option | include | plugin ;

declarations:
    declarations EOL
  | declarations directive
  | declarations entry
  | declarations error
  | %empty
  ;

file: declarations YYEOF ;
