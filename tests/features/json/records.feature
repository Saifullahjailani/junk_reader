Feature: Where the records of a JSON file are
  One object or list after another is a record each, as in NDJSON. The items of a list
  are records. In one object, each list of objects is a table called by its path, and
  all the rest of it is one row of a table called as the file.

  Scenario Outline: Records one after another, in a list or in lists, are found
    Given lines read in parts of <parts> characters
    And a file "file.json" holding <content>
    When it is read
    Then the column "id" of "file" is ["1", "2", "3"]
    And there are no issues

    Examples:
      | parts   | content                                                            |
      | 1048576 | '{"id": 1}\\n{"id": 2}\\n{"id": 3}\\n'                             |
      | 1048576 | '{"id": 1}{"id": 2} {"id": 3}'                                     |
      | 1048576 | '[{"id": 1}, {"id": 2}, {"id": 3}]'                                |
      | 1048576 | '[\\n  {\\n    "id": 1\\n  },\\n  {"id": 2},\\n  {"id": 3}\\n]\\n' |
      | 1048576 | '[{"id": 1}]\\n[{"id": 2}]\\n[{"id": 3}]'                          |
      | 1048576 | '[{"id": 1} {"id": 2},, {"id": 3},]'                               |
      | 1048576 | '\ufeff{"id": 1}\r\\n\r\\n{"id": 2}\r\\n{"id": 3}'                 |
      | 3       | '{"id": 1}\\n{"id": 2}\\n{"id": 3}\\n'                             |
      | 3       | '{"id": 1}{"id": 2} {"id": 3}'                                     |
      | 3       | '[{"id": 1}, {"id": 2}, {"id": 3}]'                                |
      | 3       | '[\\n  {\\n    "id": 1\\n  },\\n  {"id": 2},\\n  {"id": 3}\\n]\\n' |
      | 3       | '[{"id": 1}]\\n[{"id": 2}]\\n[{"id": 3}]'                          |
      | 3       | '[{"id": 1} {"id": 2},, {"id": 3},]'                               |
      | 3       | '\ufeff{"id": 1}\r\\n\r\\n{"id": 2}\r\\n{"id": 3}'                 |

  Scenario Outline: Records as real files have them are found, whatever the ending
    Given a file "<name>" of records 1, 2 and 3 in <shape>
    When it is read
    Then the column "id" of "users" is ["1", "2", "3"]
    And there are no issues

    Examples:
      | name        | shape                          |
      | users.json  | indented                       |
      | users.jsonl | indented                       |
      | users.json  | a long string, indented        |
      | users.jsonl | a long string, indented        |
      | users.json  | a long string, on one line     |
      | users.jsonl | a long string, on one line     |
      | users.json  | long strings after blank lines |
      | users.jsonl | long strings after blank lines |
      | users.json  | lines ended by CR              |
      | users.jsonl | lines ended by CR              |
      | users.json  | two lists                      |
      | users.jsonl | two lists                      |
      | users.json  | one list                       |
      | users.jsonl | one list                       |

  Scenario Outline: A document over several lines is a document, whatever the ending
    Given a file "<name>" holding <content>
    When it is read
    Then the column "id" of "users" is ["1", "2"]
    And there are no issues

    Examples:
      | name        | content                                                                                       |
      | users.json  | '{"users": [\\n{"id": 1},\\n{"id": 2}\\n]}\\n'                                                |
      | users.jsonl | '{"users": [\\n{"id": 1},\\n{"id": 2}\\n]}\\n'                                                |
      | users.json  | '[\\n{"id": 1},\\n{"id": 2}\\n]'                                                              |
      | users.jsonl | '[\\n{"id": 1},\\n{"id": 2}\\n]'                                                              |
      | users.json  | '{\\n  "users": [\\n    {\\n      "id": 1\\n    },\\n    {\\n      "id": 2\\n    }\\n  ]\\n}' |
      | users.jsonl | '{\\n  "users": [\\n    {\\n      "id": 1\\n    },\\n    {\\n      "id": 2\\n    }\\n  ]\\n}' |

  Scenario: Each list of objects in a document is a table, the rest is a row
    Given a file "file.json" with:
      """
      {"meta": {"count": 2}, "data": {"users": [{"id": 1}, {"id": 2}]}, "orders": [{"id": 7}], "tags": ["a", "b"]}
      """
    When it is read
    Then the tables are ["data.users", "orders", "file"]
    And the column "id" of "data.users" is ["1", "2"]
    And the column "id" of "orders" is ["7"]
    And the rows of "file" are [{"_line": 1, "meta_count": "2", "tags": "[\"a\", \"b\"]"}]

  Scenario: An object of objects that are alike is a table, keyed
    Given a file "file.json" with:
      """
      {"users": {"u1": {"name": "Ada"}, "u2": {"name": "Bob"}}}
      """
    When it is read
    Then the tables are ["users"]
    And the rows of "users" are [{"_line": 1, "key": "u1", "name": "Ada"}, {"_line": 1, "key": "u2", "name": "Bob"}]

  Scenario: Objects that are alike at the root are a table called as the file
    Given a file "file.json" with:
      """
      {"u1":{"id":1},"u2":{"id":2}}
      """
    When it is read
    Then the column "key" of "file" is ["u1", "u2"]

  Scenario: Objects that are too little alike are no table
    Given a file "file.json" with:
      """
      {"u1":{"n":1,"x":2},"u2":{"y":3,"z":3}}
      """
    When it is read
    Then the rows of "file" are [{"_line": 1, "u1_n": "1", "u1_x": "2", "u2_y": "3", "u2_z": "3"}]

  Scenario: A map value that is no object is a value of its own
    Given a file "file.json" with:
      """
      {"m": {"a": {"x": 1}, "b": {"x": 2}, "c": 3, "d": [1]}}
      """
    When it is read
    Then the rows of "m" are [{"_line": 1, "key": "a", "x": "1"}, {"_line": 1, "key": "b", "x": "2"}, {"_line": 1, "key": "c", "value": "3"}, {"_line": 1, "key": "d", "value": "[1]"}]

  Scenario: The key of a map and a record's own are both kept
    Given a file "file.json" with:
      """
      {"u1":{"_key":"x","n":1},"u2":{"_key":"y","n":2}}
      """
    When it is read
    Then the column "key" of "file" is ["[\"u1\", \"x\"]", "[\"u2\", \"y\"]"]
    And the issue counts of "file" are {"repeated": 2}

  Scenario: One object on one line of an NDJSON file is a record
    Given a file "file.ndjson" holding '{"id": 1, "orders": [{"o": 1}]}\n'
    When it is read
    Then the tables are ["file"]
    And the rows of "file" are [{"_line": 1, "id": "1", "orders": "[{\"o\": 1}]"}]

  Scenario: The same object in a JSON file is a document
    Given a file "file.json" holding '{"id": 1, "orders": [{"o": 1}]}\n'
    When it is read
    Then the tables are ["orders", "file"]
    And the rows of "orders" are [{"_line": 1, "o": "1"}]
    And the rows of "file" are [{"_line": 1, "id": "1"}]

  Scenario: The rest of a document whose table is called as the file has a name of its own
    Given a file "file.json" with:
      """
      {"file":[{"a":1}],"b":2}
      """
    When it is read
    Then the tables are ["file", "file_document"]
    And the rows of "file_document" are [{"_line": 1, "b": "2"}]

  Scenario: Items that are no objects are values, lists are columns
    Given a file "file.json" with:
      """
      [{"a":1},"x",3,true,null,{"b":2},[4,5]]
      """
    When it is read
    Then the rows of "file" are [{"_line": 1, "a": "1"}, {"_line": 1, "value": "x"}, {"_line": 1, "value": "3"}, {"_line": 1, "value": "true"}, {"_line": 1, "b": "2"}, {"_line": 1, "column_1": "4", "column_2": "5"}]
    And the issue counts of "file" are {"blank": 1}

  Scenario: Values one after another are records
    Given a file "file.json" holding '1\n2\n"x"'
    When it is read
    Then the column "value" of "file" is ["1", "2", "x"]

  Scenario: A list of objects and others is a table, a list of values is not
    Given a file "file.json" with:
      """
      {"a":[1,2],"b":[{"x":1},2],"c":[[1,2]],"d":{},"e":[]}
      """
    When it is read
    Then the rows of "b" are [{"_line": 1, "x": "1"}, {"_line": 1, "value": "2"}]
    And the rows of "file" are [{"_line": 1, "a": "[1, 2]", "c": "[[1, 2]]", "d": "{}", "e": "[]"}]

  Scenario: Lists of one path are one table, however they are written
    Given a file "file.json" with:
      """
      {"users":[{"a":1}],"users":[{"a":2}],"x.y":[{"a":3}],"x":{"y":[{"a":4}]}}
      """
    When it is read
    Then the tables are ["users", "x.y"]
    And the column "a" of "users" is ["1", "2"]
    And the column "a" of "x.y" is ["3", "4"]

  Scenario: Objects deeper than 20 are kept as JSON
    Given a file "file.json" holding '[{"a":{"a":{"a":{"a":{"a":{"a":{"a":{"a":{"a":{"a":{"a":{"a":{"a":{"a":{"a":{"a":{"a":{"a":{"a":{"a":{"a":{"a":1}}}}}}}}}}}}}}}}}}}}}}]'
    When it is read
    Then the column "a_a_a_a_a_a_a_a_a_a_a_a_a_a_a_a_a_a_a_a" of "file" is ["{\"a\": {\"a\": 1}}"]

  Scenario: Records are numbered by the line they begin on
    Given a file "file.json" holding '\n\n{"a": 1}\r\n{"a":\n2}\n\n{"a": 3}'
    When it is read
    Then the column "_line" of "file" is [3, 4, 7]
