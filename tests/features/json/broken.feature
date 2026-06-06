Feature: What is broken in a JSON file costs only what it must
  A broken record is dropped with its text, and reading goes on at the next one: in
  records one after another, at the next line that begins an object or list; in a
  list, at the next item that begins with the key of the last good record. What is
  broken in the keys of a document drops the rest of it.

  Scenario: A broken line costs that line only
    Given a file "file.json" holding '{"id": 1}\n{"id": 2, "a": "never closed}\n{"id": 3}\nno json\n{"id": 4}\n'
    When it is read
    Then the column "id" of "file" is ["1", "3", "4"]
    And the issue counts of "file" are {"broken": 2}
    And the lines and drops of the issues of "file" are [[2, true], [4, true]]
    And the issues of "file" are [["broken", 2, "30 characters dropped: Invalid control character at (character 29)"], ["broken", 4, "8 characters dropped: Expecting value (character 0)"]]
    And issue 1 of "file" has before "{\"id\": 2, \"a\": \"never closed}\n"
    And issue 1 of "file" has after null

  Scenario: A broken first line
    Given a file "file.json" holding '{"id": 1,,}\n{"id": 2}\n{"id": 3}\n'
    When it is read
    Then the column "id" of "file" is ["2", "3"]
    And the issues of "file" are [["broken", 1, "12 characters dropped: Expecting property name enclosed in double quotes (character 9)"]]

  Scenario Outline: A broken first line costs that line, whatever the file looks like after it
    Given a file "<name>" of records 2 to 51 after <first>
    When it is read
    Then the column "id" of "users" is the numbers 2 to 51
    And the lines and drops of the issues of "users" are [[1, true]]

    Examples:
      | name        | first                  |
      | users.json  | an object never closed |
      | users.jsonl | an object never closed |
      | users.json  | a comment              |
      | users.jsonl | a comment              |
      | users.json  | a bracket              |
      | users.jsonl | a bracket              |

  Scenario Outline: A broken first line costs that line, also when half the lines after it are broken
    Given a file "<name>" holding '{"id":0,"name" "u"}\n{"id":1}\n{"id":2 "x"}\n{"id":3}\n{"id":4 "x"}\n'
    When it is read
    Then the column "id" of "a" is ["1", "3"]
    And the lines and drops of the issues of "a" are [[1, true], [3, true], [5, true]]

    Examples:
      | name     |
      | a.json   |
      | a.ndjson |

  Scenario: A broken record far into the file is read from near it
    Given the JSON decoder is watched
    And a file "a.json" of 40000 records, every other one broken
    When it is read
    Then "a" kept 20000 rows
    And the issue counts of "a" are {"broken": 20000}
    And no broken record was read more than 70000 characters into its text

  Scenario: Lines that are no JSON together are dropped together
    Given a file "file.json" holding '1\nfoo\n4\n{"a":1}'
    When it is read
    Then the rows of "file" are [{"_line": 1, "value": "1"}, {"_line": 4, "a": "1"}]
    And the issues of "file" are [["broken", 2, "6 characters dropped: Expecting value (character 0)"]]
    And issue 1 of "file" has before "foo\n4\n"

  Scenario: A broken item costs that item only
    Given a file "file.json" with:
      """
      [{"id": 1}, {"id": 2, "x": [{"id": 9}], "y": }, {"id": 3}]
      """
    When it is read
    Then the column "id" of "file" is ["1", "3"]
    And the issues of "file" are [["broken", 1, "36 characters dropped: Expecting value (character 33)"]]
    And issue 1 of "file" has before "{\"id\": 2, \"x\": [{\"id\": 9}], \"y\": }, "

  Scenario: Items after a broken one are dropped up to one with the key of the last good one
    Given a file "file.json" with:
      """
      [{"k":1}, garbage, {"j":2}, {"k":3}]
      """
    When it is read
    Then the column "k" of "file" is ["1", "3"]
    And the issues of "file" are [["broken", 1, "18 characters dropped: Expecting value (character 0)"]]
    And issue 1 of "file" has before "garbage, {\"j\":2}, "

  Scenario: A file that is cut off keeps the records before the cut
    Given a file "file.json" holding '{"users": [{"id": 1}, {"id": 2}, {"id": 3, "na'
    When it is read
    Then the column "id" of "users" is ["1", "2"]
    And the issues of "users" are [["broken", 1, "13 characters dropped: Unterminated string starting at (character 10)"], ["broken", 1, "the file ends too early"]]
    And issue 1 of "users" has before "{\"id\": 3, \"na"
    And issue 2 of "users" has before ""
    And issue 2 of "users" has after []

  Scenario Outline: Each list or object that is not closed is told
    Given a file "file.json" holding '<content>'
    When it is read
    Then the column "a" of "<table>" is ["1"]
    And the issues of "<table>" are <issues>

    Examples:
      | content       | table | issues                                                                               |
      | [{"a":1}      | file  | [["broken", 1, "the file ends too early"]]                                           |
      | {"u":[{"a":1} | u     | [["broken", 1, "the file ends too early"], ["broken", 1, "the file ends too early"]] |

  Scenario: A key that is broken drops the rest of the document, and keeps what came before
    Given a file "file.json" with:
      """
      {"b":[{"c":1}], "a" 1, "d":[{"c":2}], "e": 3}
      """
    When it is read
    Then the tables are ["b"]
    And the column "c" of "b" is ["1"]
    And the issues of "b" are [["broken", 1, "26 characters dropped: a key is missing here"]]
    And issue 1 of "b" has before "1, \"d\":[{\"c\":2}], \"e\": 3}\n"

  Scenario: A key that is no text is broken too, and the rest found so far is a row
    Given a file "file.json" with:
      """
      {"a":1, 2: 3, "b":[{"c":1}]}
      """
    When it is read
    Then the rows of "file" are [{"_line": 1, "a": "1"}]
    And the issues of "file" are [["broken", 1, "20 characters dropped: a key is missing here"]]

  Scenario Outline: What is no JSON around a document is dropped
    Given a file "file.json" holding '<content>'
    When it is read
    Then the column "<column>" of "file" is ["1"]
    And the issues of "file" are <issues>

    Examples:
      | content               | column | issues                                                                                             |
      | garbage {"a":1}       | a      | [["broken", 1, "8 characters dropped: this is no JSON"], ["broken", 1, "the file ends too early"]] |
      | {"x":1} trailing junk | x      | [["broken", 1, "13 characters dropped: this is no JSON"]]                                          |
      | [{"a":1}] ] {"b":2}   | a      | [["broken", 1, "9 characters dropped: this is no JSON"]]                                           |

  Scenario: Numbers too long or too large for Python are kept as they are written
    Given a file "file.ndjson" holding a number of 5000 digits, then '{"n": 2}\n{"n": 1e999999999999999999999}\n{"n": -1.5E-999999999999999999999}'
    When it is read
    Then the column "n" of "file" is a number of 5000 digits, then ["2", "1e999999999999999999999", "-1.5E-999999999999999999999"]
    And there are no issues

  Scenario: A raw tab in a string is kept, and the record after it too
    Given a file "file.json" holding '{"a":"x"}\n{"a":"p\tq"}\n{"b":1}'
    When it is read
    Then the rows of "file" are [{"_line": 1, "a": "x"}, {"_line": 2, "a": "p\tq"}, {"_line": 3, "b": "1"}]
    And the issues of "file" are [["broken", 2, "line breaks or tabs in a string, kept"]]

  Scenario: A raw tab in a string of a list costs nothing but an issue
    Given a file "file.json" holding '[{"a":"x"},\n{"a":"p\tq"}]'
    When it is read
    Then "file" has 1 issues
    And issue 1 of "file" has before "{\"a\":\"p\tq\"}"
    And issue 1 of "file" has after ["p\tq"]

  Scenario: The records from a broken one on are not lost
    Given a file "a.json" of 200000 records after a broken one
    When it is read
    Then "a" kept 200002 rows
    And the issue counts of "a" are {"broken": 1}

  Scenario: A quote that is not escaped costs its record, and only its text is shown
    Given a file "a.json" of 5000 records before a quote not escaped
    When it is read
    Then "a" kept 5001 rows
    And the only issue of "a" has "Спасибо" in its before, not "Иван"

  Scenario Outline: A file with no rows is refused
    Given a file "file.json" holding '<content>'
    When it is read
    Then reading is refused with "there are no rows in it"

    Examples:
      | content  |
      |          |
      | \\x20\\n |
      | []       |
      | {}       |

  Scenario: After a broken record, the next ones are read whatever their first key
    Given a file "a.json" holding '[{"a": 1}, {"a": x, "b": {"c": [1]}}, {"k0": 1}, {"k1": 2, "a": 3}]'
    When it is read
    Then the rows of "a" are [{"_line": 1, "a": "1"}, {"_line": 1, "k0": "1"}, {"_line": 1, "k1": "2", "a": "3"}]
    And the lines and drops of the issues of "a" are [[1, true]]

  Scenario: After a broken record that ends its list, the next table is read
    Given a file "a.json" holding '{"users": [{"a": x}, {"b": "]"}], "orders": [{"o": 1}, {"o": 2}]}'
    When it is read
    Then the rows of "users" are [{"_line": 1, "b": "]"}]
    And the column "o" of "orders" is ["1", "2"]
