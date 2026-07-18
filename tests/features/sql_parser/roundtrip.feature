Feature: Texts come out exactly as they were written

  Scenario Outline: Random texts, as INSERTs and as a COPY
    Then random texts of seed <seed> come out as they were, as INSERTs and as COPY

    Examples:
      | seed |
      | 0    |
      | 1    |
      | 2    |
      | 3    |
      | 4    |
      | 5    |
      | 6    |
      | 7    |
      | 8    |
      | 9    |
      | 10   |
      | 11   |
      | 12   |
      | 13   |
      | 14   |
      | 15   |
      | 16   |
      | 17   |
      | 18   |
      | 19   |
      | 20   |
      | 21   |
      | 22   |
      | 23   |
      | 24   |
      | 25   |
      | 26   |
      | 27   |
      | 28   |
      | 29   |
      | 30   |
      | 31   |
      | 32   |
      | 33   |
      | 34   |
      | 35   |
      | 36   |
      | 37   |
      | 38   |
      | 39   |

  Scenario: The lines of a COPY: tabs between values, \N for NULL, and escapes
    Then the COPY line "1\t\\N\tx\n" is ["1", null, "x"]
    And the COPY line "a\\tb\\nc\\\\d\\re\\bf\\fg\\vh\n" is ["a\tb\nc\\d\re\bf\fg\u000bh"]
    And the COPY line "\\101\\x41\\x4\\7\\08\n" is ["AA\u0004\u0007\u00008"]
    And the COPY line "x\\N\\q\n" is ["x\\N\\q"]
    And the COPY line "\n" is [""]
    And the COPY line "a\t\r\n" is ["a", ""]
    And the COPY line "a\r" is ["a"]
