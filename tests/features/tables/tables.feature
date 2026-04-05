Feature: A file may have many tables, each with its counts, hashes and issues

  Scenario: Two names shown the same get a number
    Given a file "t.records" with:
      """
      {"table": "caf\udce9", "values": {"a": 1}}
      {"table": "caf\\xe9", "values": {"a": 2}}
      """
    When it is read
    Then the tables are ["caf\\xe9", "caf\\xe9_2"]
    And the rows of "caf\xe9_2" are [{"_line": 2, "a": "2"}]

  Scenario: An issue of the file's text goes with the table being read
    Given a file "t.records" with:
      """
      {"note": ["broken", "read on after it", "oops"]}
      {"table": "u", "values": {"a": 1}}
      {"note": ["broken", "read on after it", "again"]}
      {"table": "v", "values": {"a": 1}}
      {"note": ["broken", "read on after it", "more"]}
      """
    When it is read
    Then the issues are [["u", "broken", 1, "read on after it"], ["u", "broken", 3, "read on after it"], ["v", "broken", 5, "read on after it"]]
    And an issue on line 1 was "oops" and is []

  Scenario: A row's hash is of its values, whatever the order of its columns
    Given a file "t.records" with:
      """
      {"table": "a", "values": {"x": "1", "y": "2"}}
      {"table": "b", "values": {"y": " 2 ", "x": "1"}}
      {"table": "b", "values": {"y": "2", "x": "1", "z": null}}
      {"table": "b", "values": {"y": "2", "x": "1"}, "extra": ["e"]}
      """
    When its rows are taken
    Then rows 1 and 2 hash the same
    And rows 1 and 3 hash the same
    And rows 1 and 4 hash differently

  Scenario: Rows a dump says come in any order hash the same in any order
    Given a file "t.records" with:
      """
      {"declare": "any1", "fields": [], "in_order": false}
      {"declare": "any2", "fields": [], "in_order": false}
      {"table": "any1", "values": {"x": "1"}}
      {"table": "any1", "values": {"x": "2"}}
      {"table": "any2", "values": {"x": "2"}}
      {"table": "any2", "values": {"x": "1"}}
      {"table": "in1", "values": {"x": "1"}}
      {"table": "in1", "values": {"x": "2"}}
      {"table": "in2", "values": {"x": "2"}}
      {"table": "in2", "values": {"x": "1"}}
      """
    When its rows are taken
    Then the tables "any1" and "any2" hash the same
    And the tables "in1" and "in2" hash differently
    And the tables "in1" and "any1" hash differently

  Scenario: Rows the reader cleaned and counted itself are given as they are
    Given a file "t.records" with:
      """
      {"clean": "c", "headers": ["Id", "Id", null]}
      {"row": "c", "values": ["1", " a ", null], "extra": ["z"]}
      {"row": "c", "values": [null, null, null], "issue": ["short", "2 missing values left empty"]}
      """
    When it is read
    Then the rows of "c" are [{"_line": 2, "id": "1", "id_2": " a "}, {"_line": 3}]
    And the extras of "c" are [["z"], null]
    And the columns of "c" are [["id", "Id", "text", ["text"], true, false], ["id_2", "Id", "text", ["text"], true, false], ["column_3", null, "text", ["text"], true, false]]
    And the issues are [["c", "short", 3, "2 missing values left empty"]]
    And "c" read 2 rows and kept 2

  Scenario: A file with more tables than the most is refused
    Given files have at most 2 tables
    And a file "t.records" with:
      """
      {"table": "a", "values": {"x": 1}}
      {"table": "b", "values": {"x": 1}}
      {"table": "c", "values": {"x": 1}}
      """
    When it is read
    Then reading is refused with "it has more than 2 tables"

  Scenario: Many tables whose names are shown the same are named quickly
    Given names are shown cut to 10 characters
    And a file "t.records" of 20000 tables named "x" * 10 + a number
    When it is read in less than 10 seconds
    Then the tables are named "x" * 10, then with _2 to _20000

  Scenario: Issues of the text before the first table take little memory, and all are counted
    Given a file "t.records" of 20000 notes of 1000 characters, then a row
    When it is read with {"keep": 3} in less than 10 MB
    Then the issue counts of "t" are {"broken": 20000}
    And 3 issues are kept
