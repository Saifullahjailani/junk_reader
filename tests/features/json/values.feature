Feature: The values of JSON records
  Every value is kept as text, as it is written: numbers keep their digits, lists and
  objects deeper than columns stay JSON. A column's type comes from the kinds of value
  seen in it. What is sure to be right is fixed without an issue.

  Scenario: Values are text as written, and columns have types
    Given a file "file.json" with:
      """
      {"id": 12345678901234567890, "price": 1.10, "ok": true, "a": {"b": null}, "list": [1.10, " x "], "mix": 1}
      {"id": 2, "price": 3, "ok": false, "a": {"b": "x"}, "list": null, "mix": "y"}
      """
    When it is read
    Then the rows of "file" are [{"_line": 1, "id": "12345678901234567890", "price": "1.10", "ok": "true", "list": "[1.10, \"x\"]", "mix": "1"}, {"_line": 2, "id": "2", "price": "3", "ok": "false", "a_b": "x", "mix": "y"}]
    And the column types of "file" are {"id": "integer", "price": "decimal", "ok": "boolean", "a_b": "text", "list": "list", "mix": "text"}
    And the kinds seen in "a_b" of "file" are ["null", "string"]
    And there are no issues

  Scenario: Numbers that JSON has not are kept as they are written
    Given a file "file.json" with:
      """
      [1e400, -0.0, 1.10, NaN, Infinity, -Infinity]
      """
    When it is read
    Then the column "value" of "file" is ["1E+400", "-0.0", "1.10", "NaN", "Infinity", "-Infinity"]

  Scenario: Messy values are fixed, and what is not sure is told
    Given a file "file.json" holding '{"id": 1, "a": "x\ty", "b": "\\u0000z", "c": NaN}\n{"id": 2, "a": " x ", "a": "cafÃ©", "b": "\\ud83d"}\n{"id": null, "a": "  "}\n'
    When it is read
    Then the rows of "file" are [{"_line": 1, "id": "1", "a": "x\ty", "b": "z", "c": "NaN"}, {"_line": 2, "id": "2", "a": "[\"x\", \"café\"]", "b": "\ufffd"}]
    And the issue counts of "file" are {"broken": 1, "unreadable": 2, "repeated": 1, "encoding": 1, "blank": 1}
    And the issues of "file" are [["broken", 1, "line breaks or tabs in a string, kept"], ["unreadable", 1, "NUL characters removed"], ["repeated", 2, "given more than once, all kept"], ["encoding", 2, "utf-8 that was read as cp1252 read as utf-8"], ["unreadable", 2, "unreadable characters replaced by \ufffd"], ["blank", 3, "dropped"]]
    And issue 1 of "file" has after ["1", "x\ty", "z", "NaN"]
    And issue 6 of "file" has before "{\"id\": null, \"a\": \"  \"}"
    And issue 6 of "file" has after null

  Scenario Outline: NaN, Infinity and half an emoji end no file and cost no record
    Given a file "<name>" holding <content>
    When it is read
    Then the column "x" of "t" is ["NaN", "NaN, \"Infinity", "-Infinity", "\\ude00"]
    And the first 3 of the column "y" of "t" are ["[\"Infinity\", \"-Infinity\"]", "\ufffd \ud83d\ude00", "[\"\ufffd\"]"]

    Examples:
      | name     | content                                                                                                                                                                                     |
      | t.ndjson | '{"x": NaN, "y": [Infinity, -Infinity]}\\n{"x": "NaN, \\\\"Infinity", "y": "\\\\ude00 \\\\ud83d\\\\ude00"}\\n{"x": -Infinity, "y": ["\\\\ud83d"]}\\n{"x": "\\\\\\\\ude00", "\\\\uDE00": 1}' |
      | t.json   | '[{"x": NaN, "y": [Infinity, -Infinity]}, {"x": "NaN, \\\\"Infinity", "y": "\\\\ude00 \\\\ud83d\\\\ude00"}, {"x": -Infinity, "y": ["\\\\ud83d"]}, {"x": "\\\\\\\\ude00", "\\\\uDE00": 1}]'  |

  Scenario: A NUL byte in a value is taken out, and noted
    Given a file "file.json" holding b'{"a":"x\x00y"}\n{"a":2}'
    When it is read
    Then the column "a" of "file" is ["xy", "2"]
    And the issues of "file" are [["unreadable", 1, "NUL characters removed"]]

  Scenario: Values in another encoding than the file's are read as such
    Given a file "file.json" holding b'[{"a": "Zo\xc3\xab", "b": "Jos\xe9"}, {"a": "x"}]'
    When it is read
    Then the rows of "file" are [{"_line": 1, "a": "Zoë", "b": "José"}, {"_line": 1, "a": "x"}]
    And the issue counts of "file" are {"encoding": 1}
    And the issues of "file" are [["encoding", 1, "read as cp1250, not as utf-8"]]
    And issue 1 of "file" has before "{\"a\": \"Zoë\", \"b\": \"Jos\\xe9\"}"

  Scenario Outline: A name in cp1251 among UTF-8 ones is read as cp1251
    Given a file "<name>" with a name in cp1251 and tags in UTF-8
    When it is read
    Then the column "name" of "people" is the names Пётр and Ольга
    And the tags of row 2 of "people" are Иван as JSON

    Examples:
      | name          |
      | people.ndjson |
      | people.json   |

  Scenario: One wrong byte leaves the other letters
    Given a file "file.json" holding b'{"a":"\xc3\xa9t\xc3\xa9 \xc3\xa0 Orl\xc3\xa9ans caf\xe9"}'
    When it is read
    Then the column "a" of "file" is ["été à Orléans café"]

  Scenario Outline: A file in one encoding throughout is read in it
    Given a file "file.json" in <written> holding '<content>'
    When it is read
    Then the column "a" of "file" is ["José", "François"]
    And found "encoding" is "<encoding>"

    Examples:
      | written   | content                                  | encoding  |
      | cp1252    | [{"a": "José"}, {"a": "François"}]       | cp1252    |
      | utf-16-le | \ufeff[{"a": "José"}, {"a": "François"}] | utf-16    |
      | utf-16-be | \ufeff[{"a": "José"}, {"a": "François"}] | utf-16    |
      | utf-16-le | [{"a": "José"}, {"a": "François"}]       | utf-16-le |
      | utf-16-be | [{"a": "José"}, {"a": "François"}]       | utf-16-be |
      | utf-32    | [{"a": "José"}, {"a": "François"}]       | utf-32    |

  Scenario: Keys get a column of their own
    Given a file "file.json" with:
      """
      [{"a.b": 1, "a": {"b": 2}, "A.B": 3, "_line": 4, "": 5}]
      """
    When it is read
    Then the rows of "file" are [{"_line": 1, "a_b": "1", "a_b_2": "2", "a_b_3": "3", "line": "4", "column_5": "5"}]
    And the issue counts of "file" are {"header": 3}

  Scenario: Keys past the columns a table may have are kept in extra
    Given tables of at most 2 columns
    And a file "file.json" with:
      """
      [{"a": 1, "b": 2, "c": 3}]
      """
    When it is read
    Then the rows of "file" are [{"_line": 1, "a": "1", "b": "2"}]
    And the extras of "file" are [["{\"c\": \"3\"}"]]
    And the issues of "file" are [["long", 1, "1 keys past 2 columns, kept in extra"]]

  Scenario Outline: A value nested very deep is kept, <depth> deep
    Given a file "file.json" with a value nested <depth> deep in <brackets>
    When it is read, however deep
    Then the column "id" of "file" is ["1", "2", "3"]
    And row 2 of "file" has the start of the deep value as written

    Examples:
      | depth | brackets |
      | 1000  | [ ]      |
      | 1000  | {"a": }  |
      | 20000 | [ ]      |
      | 20000 | {"a": }  |
      | 99999 | {"a": }  |

  Scenario: A document nested very deep is kept
    Given a file "file.json" of one object nested 20000 deep
    When it is read, however deep
    Then the tables are ["file"]
    And row 1 of "file" has a value that begins with "{\"x\": {\"x\": "

  Scenario: Table names can be stored, also with a NUL or half an emoji
    Given a file "file.json" holding r'{"us\u0000ers":[{"x":1},{"x":2}],"\ud83d":[{"x":1}],"b":[{"x":1}]}'
    When it is read
    Then the tables are ["us\\x00ers", "\\ud83d", "b"]
    And every table name can be stored
