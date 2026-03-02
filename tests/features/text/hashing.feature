Feature: Hashes of rows

  Scenario: Rows hashed in order have the hash of the chain ATLAS makes
    When the rows [["1", "été", None]] are hashed in order
    Then the hash is "620ef1214c008f063c333f8005af03cda7ce18d312b5f13fa0b71be0bde1c9cb"

  Scenario: Bytes, surrogates, booleans and numbers are hashed as in ATLAS
    When the rows [["x\udce9", b"\xff\x00", True, 2.5]] are hashed in order
    Then the hash is "7dc8f317d27e8df46ac6003664120a88fdde11ef3e980005b152cbf199e87f4d"

  Scenario: A row hashed in any order has the hash of the row alone
    When the rows [["1", "été", None]] are hashed in any order
    Then the hash is "e6ee29ee2861ec45cb05397d049e77964caad974cb1a0de7178d12c8929474fe"

  Scenario Outline: No rows at all
    When the rows [] are hashed <order>
    Then the hash is "0000000000000000000000000000000000000000000000000000000000000000"
    And the counts are [0]

    Examples:
      | order        |
      | in order     |
      | in any order |

  Scenario: The order of keys doesn't matter, the order of rows does
    When the rows [{"a": 1, "b": {"c": 2, "d": 3}}, {"a": 4}] are hashed in order
    And the rows [{"b": {"d": 3, "c": 2}, "a": 1}, {"a": 4}] are hashed in order
    And the rows [{"a": 4}, {"a": 1, "b": {"c": 2, "d": 3}}] are hashed in order
    Then the counts are [2, 2, 2]
    And the first two hashes are the same, and the third differs

  Scenario Outline: A resumed hash goes on as if it never stopped
    When the rows [["a"], ["b"], ["c"]] are hashed <order>
    And the rows [["a"]] are hashed <order>, and [["b"], ["c"]] after going on
    Then the hashes are the same
    And the counts are [3, 3]

    Examples:
      | order        |
      | in order     |
      | in any order |

  Scenario: Rows hashed in any order have the same hash in every order
    When the rows [["a"], ["b"], ["b"]] are hashed in any order
    And the rows [["b"], ["a"], ["b"]] are hashed in any order
    Then the hashes are the same

  Scenario: Rows hashed in any order still tell rows apart
    When the rows [] are hashed in any order
    And the rows [["a"]] are hashed in any order
    And the rows [["a"], ["a"]] are hashed in any order
    And the rows [["b"]] are hashed in any order
    Then the hashes all differ

  Scenario: The hash of a row is the same whatever the order of columns, or an empty one more
    Given the columns of the table are ["a", "b"]
    When the row ["1", "é"] is hashed with the extra None
    And the columns of the table are ["b", "a", "c"]
    And the row ["é", "1", None] is hashed with the extra []
    Then the hashes are the same
    And the hash is "b16fc45b1863514d6ae54ed2e84dcc4bf6643bdcf422bc690430f634233d22e8"

  Scenario: Values without a column change the hash of a row
    Given the columns of the table are ["a", "b"]
    When the row ["1", "é"] is hashed with the extra None
    And the row ["1", "é"] is hashed with the extra ["x"]
    And the row ["1", None] is hashed with the extra None
    Then the hashes all differ

  Scenario: A row with half an emoji has a hash
    Given the columns of the table are ["a"]
    When the row ["\ud83d"] is hashed with the extra ["\ud83d"]
    Then the hash is "2b4e536ba6f51999c343369608f5ee5afcdad68b7835986e109d3c60a727e7de"

  Scenario: A set is hashed the same whatever PYTHONHASHSEED is
    When the rows [{"a": {"Paris", "Köln", "Málaga", "Oslo", "Riga", "Bern"}}] are hashed in order, with 4 hash seeds
    Then the hashes are the same
