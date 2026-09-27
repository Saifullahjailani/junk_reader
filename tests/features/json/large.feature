Feature: JSON files of any size are read in parts
  A record and a string go on from one part to the next, also in the first look at the
  file, and a record may be far larger than a part.

  Scenario: A long file in many parts
    Given a look at the first 50 characters
    And lines read in parts of 7 characters
    And a file "file.json" of 500 users, quoted and nested
    When it is read
    Then the users of "users" are all there, as written
    And the rows of "file" are [{"_line": 1, "n": "1"}]
    And there are no issues

  Scenario: A half emoji at the end of a part is joined with its other half
    Given lines read in parts of 3 characters
    And a file "file.json" holding '{"x": "\\ud83d\\ude00"}\n{"x": 1}'
    When it is read
    Then the column "x" of "file" is ["\ud83d\ude00", "1"]
    And there are no issues

  Scenario: A record longer than a line may be is dropped, and the next one is read
    Given a file "a.ndjson" with a note of 9 MiB
    When it is read
    Then the column "id" of "a" is ["2"]
    And the lines and drops of the issues of "a" are [[1, true]]
