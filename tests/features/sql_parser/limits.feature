Feature: Memory and time stay bounded, whatever the dump holds

  Scenario: The rows of a long INSERT come while it is read, a batch at a time
    Given an INSERT of 60000 rows, one a line, its ";" on its last
    When it is parsed, measured
    Then the first rows came before 1100000 characters were read
    And parsing took at most 5 MB

  Scenario: A quote that never closes is given up once so much waits, not at the end
    Given the parser reads ahead 4096 characters and gives up at 65536
    And 60000 lines of "INSERT INTO t VALUES ({n},'a');\n" after "INSERT INTO t VALUES (0,\"never closed\n"
    When it is parsed, measured
    Then parsing took at most 1 MB
    And 60000 rows are found
    And the kinds of the notes are ["broken"]

  Scenario Outline: A statement that can't be read yet is read again only as it grows by a part of itself
    Given <count> lines of <line> after <head>
    When it is parsed, counting what is read
    Then the parser reads at most 12 times as much as the dump has

    Examples:
      | head                                  | line                | count |
      | "INSERT INTO t VALUES ('x\\n"         | "a'';b\\n"          | 20000 |
      | "INSERT INTO t VALUES (1, /* a;\\n"   | "*/ 2, /* b;\\n"    | 10000 |
      | "INSERT INTO t VALUES ('x\\n"         | "a;b\\n"            | 20000 |
