Feature: The columns of a table are found while its records come

  Scenario: A column found later is in the rows from then on
    Given a file "t.records" with:
      """
      {"values": {"a": 1}}
      {"values": {"a": 2, "b": 3}}
      {"values": {"b": 4}}
      """
    When it is read
    Then the keys of "t" are [["_line", "a"], ["_line", "a", "b"], ["_line", "a", "b"]]
    And the column "b" of "t" is [null, "3", "4"]
    And the headers are {"t": [{"original": "a", "fixed": "a"}, {"original": "b", "fixed": "b"}]}

  Scenario: Names a database can't take are fixed, each with an issue
    Given a file "t.records" with:
      """
      {"flat": true, "values": {"a.b": 1, "a": {"b": 2}, "A.B": 3, "_line": 4, "": 5}}
      """
    When it is read
    Then the rows of "t" are [{"_line": 1, "a_b": "1", "a_b_2": "2", "a_b_3": "3", "line": "4", "column_5": "5"}]
    And the issues are [["t", "header", 1, "one more column a_b, now a_b_2"], ["t", "header", 1, "one more column a_b, now a_b_3"], ["t", "header", 1, "column 5 has no name, now column_5"]]
    And an issue on line 1 was "" and is ["column_5"]

  Scenario: The type of a column is of the kinds of value seen in it
    Given a file "t.records" with:
      """
      {"values": {"a": 1, "b": "x", "c": 1, "d": true, "e": null, "f": [1], "g": {"k": 1}}}
      {"values": {"a": 2, "b": null, "c": 2.5, "d": false, "e": null, "f": [2], "g": {"k": 2}}}
      {"values": {"h": "x"}}
      {"values": {"h": 1}}
      """
    When it is read
    Then the columns of "t" are [["a", "a", "integer", ["integer"], true, false], ["b", "b", "text", ["string", "null"], true, false], ["c", "c", "decimal", ["integer", "number"], true, false], ["d", "d", "boolean", ["boolean"], true, false], ["e", "e", "text", ["null"], true, false], ["f", "f", "list", ["list"], true, false], ["g", "g", "object", ["object"], true, false], ["h", "h", "text", ["string", "integer"], true, false]]

  Scenario: Columns declared before the rows keep the dump's types
    Given a file "t.records" with:
      """
      {"declare": "t", "fields": [{"name": "id", "type": "integer", "remote_type": "int(11)", "nullable": false, "primary_key": true}, {"name": "Name", "type": "text", "remote_type": "varchar(255)"}]}
      {"values": {"id": 1, "Name": "ann"}}
      {"values": {"id": 2, "Name": "bob", "more": "x"}}
      """
    When it is read
    Then the rows of "t" are [{"_line": 2, "id": "1", "name": "ann"}, {"_line": 3, "id": "2", "name": "bob", "more": "x"}]
    And the columns of "t" are [["id", "id", "integer", ["int(11)"], false, true], ["name", "Name", "text", ["varchar(255)"], true, false], ["more", "more", "text", ["string"], true, false]]

  Scenario: A table declared with no rows is a table all the same
    Given a file "t.records" with:
      """
      {"declare": "t", "fields": [{"name": "id", "type": "integer", "remote_type": "int"}]}
      """
    When it is read
    Then the tables are ["t"]
    And "t" read 0 rows and kept 0

  Scenario: The values of keys past the most columns are kept in the extra values
    Given tables have at most 2 columns
    And a file "t.records" with:
      """
      {"values": {"a": 1, "b": 2, "c": 3, "d": null}}
      """
    When it is read
    Then the rows of "t" are [{"_line": 1, "a": "1", "b": "2"}]
    And the extras of "t" are [["{\"c\": \"3\"}"]]
    And the issues are [["t", "long", 1, "1 keys past 2 columns, kept in extra"]]

  Scenario: Objects deeper than the most are kept as their JSON
    Given objects are made columns 2 deep at most
    And a file "t.records" with:
      """
      {"flat": true, "values": {"a": {"b": {"c": 1}}, "e": {}, "l": [{"x": 1}]}}
      """
    When it is read
    Then the rows of "t" are [{"_line": 1, "a_b": "{\"c\": 1}", "e": "{}", "l": "[{\"x\": 1}]"}]
    And there are no issues

  Scenario: Columns declared past the most are not made, and their values go to the extra values
    Given tables have at most 2 columns
    And a file "t.records" with:
      """
      {"declare": "t", "fields": [{"name": "a", "type": "integer", "remote_type": "int"}, {"name": "b", "type": "text", "remote_type": "text"}, {"name": "c", "type": "text", "remote_type": "text"}]}
      {"values": {"a": 1, "b": "x", "c": "y"}}
      """
    When it is read
    Then the keys of "t" are [["_line", "a", "b"]]
    And the extras of "t" are [["{\"c\": \"y\"}"]]
    And the issues are [["t", "header", 1, "1 columns past 2 columns: their values go to extra"], ["t", "long", 2, "1 keys past 2 columns, kept in extra"]]

  Scenario: Values nested as deep as JSON allows are kept under Python's own recursion limit
    Given Python's recursion limit is 1000
    And a file "t.records" of a list and an object, each 990 deep
    When it is read
    Then the list and the object are kept as their JSON, texts trimmed
    And importing junk_reader leaves Python's recursion limit as it is

  Scenario: Columns past the most of all tables of a file go to the extra values
    Given the limit tables.MAX_ALL_COLUMNS is 3
    And a file "t.records" with:
      """
      {"table": "u", "values": {"a": 1, "b": 2}}
      {"table": "v", "values": {"c": 3, "d": 4}}
      {"declare": "w", "fields": [{"name": "e", "type": "text", "remote_type": "text"}]}
      """
    When it is read
    Then the keys of "v" are [["_line", "c"]]
    And the extras of "v" are [["{\"d\": \"4\"}"]]
    And the issues are [["v", "long", 2, "1 keys past 3 columns in the file, kept in extra"], ["w", "header", 3, "1 columns past 3 columns in the file: their values go to extra"]]
