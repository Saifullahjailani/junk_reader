Feature: A JSON file made to be hard to read costs time and memory as its size does
  Numbers Python can't hold, text that is broken in many places at once, and lists
  too long to hold as one value are read in time and memory that grow with the file,
  not faster.

  Scenario: A broken line before many blank lines is passed over in one go
    Given a file "a.ndjson" made of '{"a": 1}\n{"a": x\n' + '\n' * 300000 + 'z\n{"a": 2}\n'
    When it is read in less than 3 seconds
    Then the column "a" of "a" is ["1", "2"]
    And the lines and drops of the issues of "a" are [[2, true]]

  Scenario: A broken record that many others begin in is read once more at most
    Given a file "a.json" made of '[{"a": 1}, x ' + ' {"a":' * 200000 + ' 2}]'
    When it is read in less than 3 seconds
    Then the column "a" of "a" is ["1"]
    And "a" has 3 issues

  Scenario: Many records begun in a record too deep to read cost the text after it once
    Given a file "a.json" made of '[{"a": 1}, ' + '{"a": ' * 500000 + '1' + '}' * 500000 + ']'
    When it is read in less than 5 seconds
    Then the column "a" of "a" is ["1"]

  Scenario: A record nested as deep as may be read is kept, in bounded memory
    Given a file "a.json" made of '[{"a": 1}, {"a": 2, "v": ' + '[' * 99999 + '1' + ']' * 99999 + '}]'
    When it is read in less than 150 MB
    Then "a" kept 2 rows

  Scenario: A long list in a document is a table of its own
    Given a file "a.json" made of '{"id": 1, "tags": [1, 2], "v": [' + ', '.join(['"' + 'x' * 10000 + '"'] * 2000) + ']}'
    When it is read in less than 60 MB
    Then the tables are ["v", "a"]
    And "v" kept 2000 rows
    And the column types of "a" are {"id": "integer", "tags": "list"}

  Scenario: A long list of lists in a document is a table of its own
    Given a file "a.json" made of '{"v": [' + ', '.join(['[1, "' + 'x' * 10000 + '"]'] * 2000) + ']}'
    When it is read in less than 60 MB
    Then "v" kept 2000 rows
    And the column types of "v" are {"column_1": "integer", "column_2": "text"}

  Scenario Outline: A record longer than a line of text may be is dropped, and the records after it are read
    Given records as long as a line of text may be, which is 1000 characters here
    And a look at the first 50 characters
    And a file "a.ndjson" made of '{"a": 1}\n{"a": "' + 'x' * 3000000 + '<end>\n{"a": 2}\n'
    When it is read
    Then the column "a" of "a" is ["1", "2"]
    And the lines and drops of the issues of "a" are [[2, true]]

    Examples:
      | end |
      | "}  |
      |     |

  Scenario: The rest of a long document is in rows of a few thousand values
    Given rows of the rest of a document of at most 2 values
    And a file "a.json" holding '{"a": 1, "b": 2, "c": {"d": 3, "e": [{"x": 1}]}, "f": 4, "f": 5}'
    When it is read
    Then the tables are ["a", "c.e"]
    And the rows of "a" are [{"_line": 1, "a": "1", "b": "2"}, {"_line": 1, "c_d": "3", "f": "4"}, {"_line": 1, "f": "5"}]

  Scenario Outline: A BOM of files put together is passed over
    Given a file "<name>" holding <content>
    When it is read
    Then the column "a" of "a" is ["1", "2"]
    And there are no issues

    Examples:
      | name     | content                                     |
      | a.ndjson | '{"a": 1}\\n\ufeff{"a": 2}\\n'           |
      | a.json   | '\ufeff[{"a": 1}]\\n\ufeff[{"a": 2}]\\n' |
      | a.json   | '[{"a": 1},\ufeff{"a": 2}]'                |

  Scenario: The keys of an object past the most it keeps are kept as their JSON text
    Given the limit readers.json.parser.MOST_KEYS is 2
    And a file "a.json" holding '[{"a": 1, "b": 2, "c": 3, "c": [4], "d": {"e": "x"}}]'
    When it is read
    Then the rows of "a" are [{"_line": 1, "a": "1", "b": "2", "more_keys": "{\"c\": 3, \"c\": [4], \"d\": {\"e\": \"x\"}}"}]
    And the issue counts of "a" are {"long": 1}
