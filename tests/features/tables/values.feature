Feature: Each value of a record is kept as clean text

  Scenario: Every kind of value becomes text, numbers as they are written
    Given a file "t.records" with:
      """
      {"values": {"s": " a ", "b": true, "f": false, "i": 7, "d": 1.10, "n": null, "l": [1, " x ", {"k": 2.50}], "o": {"k": " v "}}}
      """
    When it is read
    Then the rows of "t" are [{"_line": 1, "s": "a", "b": "true", "f": "false", "i": "7", "d": "1.10", "l": "[1, \"x\", {\"k\": 2.50}]", "o": "{\"k\": \"v\"}"}]
    And there are no issues

  Scenario: A NUL and mojibake are fixed with an issue, and spaces without one
    Given a file "t.records" with:
      """
      {"values": {"a": "x\u0000y", "b": "cafÃ©", "c": "\t y\u00a0", "d": "  ", "e": "a b"}, "extra": ["Ã©\u0000"]}
      """
    When it is read
    Then the rows of "t" are [{"_line": 1, "a": "xy", "b": "café", "c": "y", "e": "a b"}]
    And the extras of "t" are [["é"]]
    And the issues are [["t", "unreadable", 1, "NUL characters removed (2 values)"], ["t", "encoding", 1, "utf-8 that was read as cp1252 read as utf-8 (2 values)"]]

  Scenario: Values in another encoding are read in it, with one issue for the row
    Given a file "t.records" holding b'{"values": {"a": "Zo\xc3\xab", "b": "Jos\xe9", "c": "caf\xe9"}}\n'
    When it is read
    Then the rows of "t" are [{"_line": 1, "a": "Zoë", "b": "José", "c": "café"}]
    And the issues are [["t", "encoding", 1, "read as cp1252, not as utf-8 (2 values)"]]
    And an issue on line 1 was "{\"values\": {\"a\": \"Zoë\", \"b\": \"Jos\\xe9\", \"c\": \"caf\\xe9\"}}" and is ["Zoë", "José", "café"]

  Scenario: The values of a key given twice are all kept
    Given a file "t.records" with:
      """
      {"values": {"id": 1, "a": {"$twice": [1, " x "]}}}
      """
    When it is read
    Then the rows of "t" are [{"_line": 1, "id": "1", "a": "[1, \"x\"]"}]
    And the issues are [["t", "repeated", 1, "given more than once, all kept"]]
    And an issue on line 1 was "{\"values\": {\"id\": 1, \"a\": {\"$twice\": [1, \" x \"]}}}" and is ["1", "[1, \"x\"]"]

  Scenario: What the reader fixed is noted with the row as it is kept
    Given a file "t.records" with:
      """
      {"values": {"a": "x"}, "extra": [" y ", ""], "fixes": [["long", "2 values more than columns, kept in extra"]]}
      """
    When it is read
    Then the rows of "t" are [{"_line": 1, "a": "x"}]
    And the extras of "t" are [["y", ""]]
    And the issues are [["t", "long", 1, "2 values more than columns, kept in extra"]]
    And an issue on line 1 was "{\"values\": {\"a\": \"x\"}, \"extra\": [\" y \", \"\"], \"fixes\": [[\"long\", \"2 values more than columns, kept in extra\"]]}" and is ["x", "y", ""]

  Scenario: A blank row is dropped, and a row with an empty extra value is not
    Given a file "t.records" with:
      """
      {"values": {"a": "1"}}
      {"values": {"a": " ", "b": null}}
      {"values": {}}
      {"values": {"a": null}, "extra": [""]}
      """
    When it is read
    Then the rows of "t" are [{"_line": 1, "a": "1"}, {"_line": 4}]
    And the extras of "t" are [null, [""]]
    And the issue counts of "t" are {"blank": 2}
    And an issue on line 3 was "{\"values\": {}}" and is null
    And "t" read 4 rows and kept 2

  Scenario: Only the first issues of a kind are kept, and all are counted
    Given a file "t.records" with:
      """
      {"values": {}}
      {"values": {}}
      {"values": {}}
      {"values": {"a": 1}}
      """
    When its rows are taken telling each issue
    Then the issue counts of "t" are {"blank": 3}
    And 2 issues are kept and 2 told

  Scenario: The row an issue keeps is cut as the text it was is
    Given the limit issues.MOST_CHARS is 5
    And a file "t.records" with:
      """
      {"values": {"a": "x"}, "extra": ["22", "333", "4444"], "fixes": [["long", "3 values more than columns, kept in extra"]]}
      """
    When it is read
    Then the extras of "t" are [["22", "333", "4444"]]
    And an issue on line 1 was "{\"val" and is ["x", "22", "33"]
