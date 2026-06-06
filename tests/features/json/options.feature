Feature: What a JSON file is said to be
  `format` says where its records are, `record_path` which object or list is a table,
  `encoding` what it is written in, and `table` what what has no name is called.

  Scenario Outline: Records are at the path given, and the rest is there too
    Given a file "a.json" with:
      """
      {"data": {"prices": {"tea": 2, "rum": {"de": 9}}, "tags": ["a", "b"]}, "users": [{"id": 1}], "v": 1}
      """
    When it is read with {"record_path": "<path>"}
    Then the rows of "<path>" are <rows>
    And the column "v" of "a" is ["1"]

    Examples:
      | path        | rows                                                                              |
      | data.prices | [{"_line": 1, "key": "tea", "value": "2"}, {"_line": 1, "key": "rum", "de": "9"}] |
      | data.tags   | [{"_line": 1, "value": "a"}, {"_line": 1, "value": "b"}]                          |
      | users       | [{"_line": 1, "id": "1"}]                                                         |

  Scenario: Records at the path given below objects that look alike
    Given a file "file.json" with:
      """
      {"meta":{"a":1,"b":2},"info":{"a":1,"b":3},"data":{"users":[{"id":1},{"id":2},{"id":3}]}}
      """
    When it is read with {"record_path": "data.users"}
    Then the column "id" of "data.users" is ["1", "2", "3"]
    And the rows of "file" are [{"_line": 1, "meta_a": "1", "meta_b": "2", "info_a": "1", "info_b": "3"}]

  Scenario: The map at the path given is a table, and other maps below the root too
    Given a file "file.json" with:
      """
      {"users":{"1":{"id":1},"2":{"id":2}},"orders":{"1":{"id":7},"2":{"id":8}}}
      """
    When it is read with {"record_path": "users"}
    Then the tables are ["users", "orders"]
    And the column "id" of "users" is ["1", "2"]
    And the column "key" of "orders" is ["1", "2"]

  Scenario: Objects at the root that are alike are no table when a path is given
    Given a file "file.json" with:
      """
      {"u1":{"id":1},"u2":{"id":2},"x":[{"id":3}]}
      """
    When it is read with {"record_path": "x"}
    Then the column "id" of "x" is ["3"]
    And the rows of "file" are [{"_line": 1, "u1_id": "1", "u2_id": "2"}]

  Scenario: No records at the path given
    Given a file "a.json" with:
      """
      {"data": {"people": [{"id": 1}]}}
      """
    When it is read with {"record_path": "data.users"}
    Then reading is refused with "no records at 'data.users'"

  Scenario: A path given for records one after another
    Given a file "file.json" with:
      """
      [{"id": 1}]
      """
    When it is read with {"record_path": "x"}
    Then reading is refused with "no records at 'x'"

  Scenario: A document read as lines is one record
    Given a file "a.json" holding '{"users": [{"id": 1}, {"id": 2}]}\n'
    When it is read with {"format": "lines"}
    Then the tables are ["a"]
    And the rows of "a" are [{"_line": 1, "users": "[{\"id\": 1}, {\"id\": 2}]"}]

  Scenario: Records one after another read as documents are documents
    Given a file "a.ndjson" holding '{"users": [{"id": 1}, {"id": 2}]}\n{"users": [{"id": 1}, {"id": 2}]}\n'
    When it is read with {"reader": "json", "format": "document"}
    Then the column "id" of "users" is ["1", "2", "1", "2"]

  Scenario: Objects one after another read as documents are a row each
    Given a file "file.json" holding '{"id": 1}\n{"id": 2}\n'
    When it is read with {"format": "document"}
    Then the rows of "file" are [{"_line": 1, "id": "1"}, {"_line": 2, "id": "2"}]

  Scenario: The table of what has no name of its own is called as given
    Given a file "a.json" holding '[{"id": 1}]'
    When it is read with {"table": "people"}
    Then the tables are ["people"]

  Scenario: The encoding given is used for every line
    Given a file "a.json" holding b'[{"a": "Zo\xeb"}]'
    When it is read with {"encoding": "cp1251"}
    Then the column "a" of "a" is ["Zoл"]
    And found "encoding" is "cp1251"
    And there are no issues

  Scenario Outline: An encoding that is none is refused
    Given a file "a.json" holding '[{"id": 1}]'
    When it is read with {"encoding": "<encoding>"}
    Then reading is refused with "encoding"

    Examples:
      | encoding |
      | hex      |
      | klingon  |

  Scenario: The file is known as JSON by its first bytes
    Given a file "a.data" holding '  [{"id": 1}]'
    When it is read
    Then the rows of "a" are [{"_line": 1, "id": "1"}]

  Scenario: Reading goes on after the rows given before, from the start of the file
    Given a file "file.json" holding '{"id": 1}\nbroken\n{"id": 2}\n{"id": 3}\n'
    When it is read again after 2 rows
    Then the rows of "file" are [{"_line": 4, "id": "3"}]
    And the issue counts of "file" are {"broken": 1}

  Scenario: A path is never found in records read as lines
    Given a file "file.json" with:
      """
      {"users": [{"id": 1}]}
      """
    When it is read with {"format": "lines", "record_path": "users"}
    Then reading is refused with "no records at 'users'"

  Scenario Outline: A record path that is no text is a TypeError
    Given a file "a.json" holding '{"data": {"users": [{"id": 1}]}}'
    Then reading it with <options> is a TypeError

    Examples:
      | options                              |
      | {"record_path": ["data", "users"]}   |
      | {"record_path": ""}                  |
      | {"format": ["lines"]}                |
