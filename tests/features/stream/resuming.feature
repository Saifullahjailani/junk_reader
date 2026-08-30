Feature: A stream goes on from the place an earlier one was at

  Scenario Outline: Read in two parts, the rows and tables are those read at once
    Given a file "t.rows" with:
      """
      {"a": 1}
      !note
      {"a": " "}
      {"a": 2, "b": "x"}
      !note
      {"a": 3}
      {"c": 4}
      """
    And the reader's options {"places": "<places>"}
    When 2 rows are read and its place is kept
    And it is read on from there
    Then the rows read in two parts are those read at once, and so are the tables
    And the rows read on from there are on lines [6, 7]
    And it went on from the place
    And the issue counts of "t" are {"blank": 1, "broken": 2}

    Examples:
      | places |
      | again  |
      | exact  |

  Scenario: A reader that can't tell its place gives no place, and reads all again
    Given a file "t.rows" with:
      """
      {"a": 1}
      {"a": 2}
      """
    And the reader's options {"places": "none"}
    When 1 rows are read and its place is kept
    And it is read on from there
    Then the place is None
    And the rows read on from there are on lines [1, 2]

  Scenario: A place of another version is read again from the start
    Given a file "t.rows" with:
      """
      {"a": 1}
      {"a": 2}
      """
    When 1 rows are read and its place is kept
    And the place is of another version
    And it is read on from there
    Then the rows read on from there are on lines [1, 2]
    And it did not go on from the place, which is of a version that isn't PLACE_VERSION
    And "t" read 2 rows and kept 2

  Scenario: A place without its keys is a TypeError, before the file is opened
    Given a file "t.rows" with:
      """
      {"a": 1}
      {"a": 2}
      """
    When 1 rows are read and its place is kept
    Then reading on from a place without "reader" is a TypeError

  Scenario Outline: A place forged with its check made again is a TypeError: <change>
    Given a file "t.csv" with:
      """
      a,b
      1,2
      3,4
      5,6
      """
    When 2 rows are read and its place is kept
    Then reading on from it changed as <change> is a TypeError

    Examples:
      | change                      |
      | reader.line = "x"           |
      | reader.line = -5            |
      | reader.line = true          |
      | reader = {"z": 1}           |
      | records = -1                |
      | records = "1"               |
      | reader = []                 |
      | tables.tables = 5           |
      | tables.tables.0 = {}        |
      | tables.tables.0.read = 1    |

  Scenario: A file that has fewer rows than before is refused
    Given a file "t.rows" holding "#" * 5000 + '\n{"a": 1}\n{"a": 2}\n{"a": 3}\n'
    When 3 rows are read and its place is kept
    And the file now holds "#" * 5000 + '\n{"a": 1}\n{"a": 2}\n'
    And it is read on from there
    Then reading is refused with "it has fewer rows than when it was read before"

  Scenario Outline: A place that was changed is refused: <change>
    Given a file "t.rows" with:
      """
      {"a": 1}
      {"a": 2}
      {"a": 3}
      """
    When 1 rows are read and its place is kept
    And the place is changed: <change>
    And it is read on from there
    Then reading is refused with "resume_from is not a place of this file read this way"

    Examples:
      | change                                 |
      | {"records": -1}                        |
      | {"records": "1"}                       |
      | {"records": 0}                         |
      | {"reader": {"line": 1}}                |
      | {"reader": []}                         |
      | {"tables": {"last": "x", "tables": []}} |
      | {"tables": 7}                          |
      | {"start": 99999}                       |
      | {"start": "4"}                         |
      | {"check": "0"}                         |
      | {"check": null}                        |

  Scenario: A place with a number too long to write is refused
    Given a file "t.rows" with:
      """
      {"a": 1}
      {"a": 2}
      """
    When 1 rows are read and its place is kept
    And the place counts records with a number of 5000 digits
    And it is read on from there
    Then reading is refused with "resume_from is not a place of this file read this way"

  Scenario: A place nested deeper than Python can call is refused
    Given a file "t.rows" with:
      """
      {"a": 1}
      {"a": 2}
      """
    When 1 rows are read and its place is kept
    And the reader's part of the place is nested 100000 deep
    And it is read on from there
    Then reading is refused with "resume_from is not a place of this file read this way"

  Scenario: A place of another file is refused
    Given a file "t.rows" with:
      """
      {"a": 1}
      {"a": 2}
      """
    When 1 rows are read and its place is kept
    And the file now holds:
      """
      {"b": 1}
      {"b": 2}
      """
    And it is read on from there
    Then reading is refused with "resume_from is not a place of this file read this way"

  Scenario: A place of another reader, or of other options, is refused
    Given a file "t.rows" with:
      """
      {"a": 1}
      {"a": 2}
      """
    And the reader's options {"places": "exact"}
    When 1 rows are read and its place is kept
    And the reader's options {"places": "again"}
    And it is read on from there
    Then reading is refused with "resume_from is not a place of this file read this way"

  Scenario: A file that grew at its end goes on with the rows added
    Given a file "t.rows" with:
      """
      {"a": 1}
      {"a": 2}
      """
    And the reader's options {"places": "exact"}
    When 2 rows are read and its place is kept
    And the file now holds:
      """
      {"a": 1}
      {"a": 2}
      {"a": 3}
      """
    And it is read on from there
    Then the rows read on from there are on lines [3]
    And it went on from the place
