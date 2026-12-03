/**
 * @file Beancount's syntax for tree-sitter, as adzuki reads it.
 * @license Apache-2.0
 *
 * Every token comes from src/scanner.c, a port of adzuki's lexer
 * (crates/adzuki-syntax/src/lexer.rs), which is Beancount's flex lexer: the
 * same tokens at the same places, indents and org-style lines included. The
 * rules follow crates/adzuki-syntax/grammar/beancount.y; its empty
 * productions become `optional` and its left-recursive lists `repeat`.
 */

/// <reference types="tree-sitter-cli/dsl" />
// @ts-check

const PREC = { add: 1, mul: 2, neg: 3 };

module.exports = grammar({
  name: 'beancount',

  // the order is scanner.c's `enum Token`
  externals: $ => [
    $._whitespace,
    $.comment,
    $.ignored_line,
    $._eol,
    $._indent,
    $.date,
    $.number,
    $.string,
    $.account,
    $.currency,
    $._capital,
    $.key,
    $.bool,
    $.null,
    $.tag,
    $.link,
    'txn',
    'balance',
    'open',
    'close',
    'commodity',
    'pad',
    'event',
    'query',
    'custom',
    'price',
    'note',
    'document',
    'pushtag',
    'poptag',
    'pushmeta',
    'popmeta',
    'option',
    'plugin',
    'include',
    '|',
    '@@',
    '@',
    '{{',
    '}}',
    '{',
    '}',
    ',',
    '~',
    '+',
    '-',
    '/',
    '(',
    ')',
    '#',
    '*',
    ':',
    $.flag,
    $._error,
    $._eof,
    $._recovering,
  ],

  extras: $ => [$._whitespace, $.comment, $.ignored_line],

  rules: {
    file: $ => repeat(choice($._eol, $._directive, $._entry)),

    _end: $ => choice($._eol, $._eof),

    // values

    _currency: $ => choice($.currency, alias($._capital, $.currency)),

    _number_expr: $ => choice(
      $.number,
      $.binary_expr,
      $.unary_expr,
      $.paren_expr,
    ),
    binary_expr: $ => choice(
      prec.left(PREC.add, seq($._number_expr, choice('+', '-'), $._number_expr)),
      prec.left(PREC.mul, seq($._number_expr, choice('*', '/'), $._number_expr)),
    ),
    unary_expr: $ => prec(PREC.neg, seq(choice('-', '+'), $._number_expr)),
    paren_expr: $ => seq('(', $._number_expr, ')'),

    amount: $ => seq($._number_expr, $._currency),

    // `maybe_number maybe_currency`, neither empty here
    _incomplete_amount: $ => choice(
      seq($._number_expr, optional($._currency)),
      $._currency,
    ),

    _tags_links: $ => repeat1(choice($.tag, $.link)),

    key_value: $ => seq($.key, ':', optional($._value)),
    _value: $ => choice(
      $.string,
      $.account,
      $.date,
      $._currency,
      $.tag,
      $.bool,
      $.null,
      $._number_expr,
      $.amount,
    ),

    _key_value_line: $ => seq($._indent, $.key_value, $._end),
    _blank_line: $ => seq($._indent, $._end),
    _key_value_list: $ => repeat1(choice($._blank_line, $._key_value_line)),

    // transactions

    _txn: $ => choice(
      'txn',
      $.flag,
      alias('*', $.flag),
      alias('#', $.flag),
      alias($._capital, $.flag),
    ),

    transaction: $ => seq(
      $.date,
      $._txn,
      repeat(choice($.string, '|')),
      optional($._tags_links),
      $._end,
      repeat(choice(
        $._blank_line,
        seq($._indent, $._tags_links, $._end),
        $._key_value_line,
        $.posting,
      )),
    ),

    _optflag: $ => choice(
      $.flag,
      alias('*', $.flag),
      alias('#', $.flag),
      alias($._capital, $.flag),
    ),

    posting: $ => seq(
      $._indent,
      optional($._optflag),
      $.account,
      optional($._incomplete_amount),
      optional($.cost_spec),
      optional(seq(choice('@', '@@'), optional(alias($._incomplete_amount, $.price_annotation)))),
      $._end,
    ),

    cost_spec: $ => choice(
      seq('{', optional($._cost_comp_list), '}'),
      seq('{{', optional($._cost_comp_list), '}}'),
    ),
    _cost_comp_list: $ => choice(
      seq($._cost_comp, repeat(seq(',', $._cost_comp))),
      repeat1(seq(',', $._cost_comp)),
    ),
    _cost_comp: $ => choice($.compound_amount, $.date, $.string, '*'),
    compound_amount: $ => choice(
      $._currency,
      seq($._number_expr, optional($._currency)),
      seq(optional($._number_expr), '#', optional($._number_expr), $._currency),
    ),

    // the other entries

    _currency_list: $ => choice(
      seq($._currency, repeat(seq(',', $._currency))),
      repeat1(seq(',', $._currency)),
    ),

    open: $ => seq($.date, 'open', $.account, optional($._currency_list), optional($.string), $._end,
      optional($._key_value_list)),
    close: $ => seq($.date, 'close', $.account, $._end, optional($._key_value_list)),
    commodity: $ => seq($.date, 'commodity', $._currency, $._end, optional($._key_value_list)),
    pad: $ => seq($.date, 'pad', $.account, $.account, $._end, optional($._key_value_list)),
    balance: $ => seq($.date, 'balance', $.account,
      choice($.amount, seq($._number_expr, '~', $._number_expr, $._currency)),
      $._end, optional($._key_value_list)),
    price: $ => seq($.date, 'price', $._currency, $.amount, $._end, optional($._key_value_list)),
    event: $ => seq($.date, 'event', $.string, $.string, $._end, optional($._key_value_list)),
    query: $ => seq($.date, 'query', $.string, $.string, $._end, optional($._key_value_list)),
    note: $ => seq($.date, 'note', $.account, $.string, optional($._tags_links), $._end,
      optional($._key_value_list)),
    document: $ => seq($.date, 'document', $.account, $.string, optional($._tags_links), $._end,
      optional($._key_value_list)),
    custom: $ => seq($.date, 'custom', $.string, repeat($._custom_value), $._end,
      optional($._key_value_list)),
    _custom_value: $ => choice($.string, $.date, $.bool, $.amount, $._number_expr, $.account),

    _entry: $ => choice(
      $.transaction, $.balance, $.open, $.close, $.pad, $.document, $.note, $.event,
      $.price, $.commodity, $.query, $.custom,
    ),

    // directives without a date

    pushtag: $ => seq('pushtag', $.tag, $._end),
    poptag: $ => seq('poptag', $.tag, $._end),
    pushmeta: $ => seq('pushmeta', $.key_value, $._end),
    popmeta: $ => seq('popmeta', $.key, ':', $._end),
    option: $ => seq('option', $.string, $.string, $._end),
    include: $ => seq('include', $.string, $._end),
    plugin: $ => seq('plugin', $.string, optional($.string), $._end),

    _directive: $ => choice(
      $.pushtag, $.poptag, $.pushmeta, $.popmeta, $.option, $.include, $.plugin,
    ),
  },
});
