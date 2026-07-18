Feature: Rows that can't be read are an issue, and reading goes on after them

  Scenario: Rows that can't be read, and a row cut at the end
    Given the dump holding "INSERT INTO t VALUES (1,'a'),(2,[b),(3,'c'),(4,'d';\nINSERT INTO t VALUES (5,'e'),(6,'never closed),(7,7);\nINSERT INTO t VALUES (8,8);\nCOPY c (a) FROM stdin;\n9\n\\.\nINSERT INTO t VALUES (9,'a'),(10,'cut"
    When it is parsed
    Then the parsed values of "t" are [["1", "a"], ["3", "c"], ["5", "e"], ["7", "7"], ["8", "8"], ["9", "a"]]
    And the parsed values of "c" are [["9"]]
    And the dropped texts hold ["(2,[b)", "(4,'d'", "never closed", "cut"]
    And the notes are [["broken", 1, "dropped: a row that can't be read", "(2,[b),", null], ["broken", 1, "dropped: a row that can't be read", "(4,'d'", null], ["broken", 2, "dropped: a row that can't be read", "(6,'never closed),", null], ["broken", 7, "dropped: a row starts here and never ends", "(10,'cut", null]]

  Scenario: Rows that aren't in parentheses
    Given the dump holding "INSERT INTO t VALUES 5;\nINSERT INTO t VALUES (6);\n"
    When it is parsed
    Then the parsed values of "t" are [["6"]]
    And the notes are [["broken", 1, "dropped: a row that can't be read", "5", null]]

  Scenario: A quote that never closes before the next statement drops its rows, not the statement
    Given the dump:
      """
      INSERT INTO t VALUES (1,'a'),(2,'b);
      INSERT INTO t VALUES (4,'d');
      """
    When it is parsed
    Then the parsed values of "t" are [["1", "a"], ["4", "d"]]
    And the notes are [["broken", 1, "dropped: a row that can't be read", "(2,'b)", null]]

  Scenario: A quote that never closes before the end loses its row, not the rows after it
    Given the dump holding "INSERT INTO t VALUES (1,\"a),(2,'b'),(3,'c');\n"
    When it is parsed
    Then the parsed values of "t" are [["2", "b"], ["3", "c"]]
    And the notes are [["broken", 1, "dropped: a row starts here and never ends", "(1,\"a),", null]]

  Scenario: A string that never closes at the end loses the text up to the next statement
    Given the dump holding "CREATE TABLE t (a text DEFAULT 'x);\nINSERT INTO t VALUES (1);\n"
    When it is parsed
    Then what is found is [["created", "t", 1], ["rows", "t", 2]]
    And the fields of "t" are []
    And there are no notes

  Scenario: An INSERT whose last row has every value, and only its ";" is missing
    Given the dump holding "INSERT INTO t VALUES (1) ON CONFLICT DO NOTHING"
    When it is parsed
    Then the parsed values of "t" are [["1"]]
    And there are no notes

  Scenario Outline: Rows and tables that never close are each read once, not once for each that follows
    Given 400 lines of <line> after <head>
    When it is parsed, counting what is read
    Then the parser reads at most 4 times as much as the dump has
    And there are <notes> notes

    Examples:
      | head                                                             | line                                                | notes |
      | "CREATE TABLE [dbo].[t]([id] [int], [n] [nvarchar](50))\\nGO\\n" | "INSERT [dbo].[t] ([id], [n]) VALUES ({n}, N'a'\\n" | 400   |
      | "CREATE TABLE `t` (`id` int, `n` text);\\n"                      | "INSERT INTO `t` VALUES ({n},'a'\\n"                | 400   |
      | "CREATE TABLE `t` (`id` int, `n` text);\\n"                      | "INSERT INTO `t` VALUES ({n},'a'b\\n"               | 400   |
      | ""                                                               | "CREATE TABLE t{n} (a int, b text,\\n"              | 0     |

  Scenario: A row that never closes before the next statement loses only itself
    The text up to the next INSERT is dropped, as at the dump's end; the rows of that
    INSERT are kept, also when a ";" comes after them.
    Given the dump:
      """
      INSERT INTO `t` VALUES (1, 2
      INSERT INTO `t` VALUES (3, 4);
      INSERT INTO `t` VALUES (5, 6), (7
      INSERT INTO `t` VALUES (8, 9), (10, 11);
      """
    When it is parsed
    Then the parsed values of "t" are [["3", "4"], ["5", "6"], ["8", "9"], ["10", "11"]]
    And what is found is [["rows", "t", 2], ["rows", "t", 3], ["rows", "t", 4]]
    And the notes are [["broken", 1, "dropped: a row starts here and never ends", "(1, 2\n", null], ["broken", 3, "dropped: a row starts here and never ends", "(7\n", null]]

  Scenario: CREATE TABLEs that never close are each a table with no columns
    Given the dump:
      """
      CREATE TABLE a (id int, name text,
        CREATE TABLE `b` (x int, y text DEFAULT 'it''s',
      CREATE TABLE c (z int
      """
    When it is parsed
    Then what is found is [["created", "a", 1], ["created", "b", 2], ["created", "c", 3]]
    And the fields of "b" are []
    And there are no notes

  Scenario: After a row that never ends, SQL Server's lines are read as lines
    A GO tells it is SQL Server's only after the lines before it waited: after the
    row that never ends, each line that starts a statement ends the one before it.
    Given the dump:
      """
      INSERT INTO t VALUES (1, NOW(
      INSERT INTO t VALUES (2, 'b')
      UPDATE t SET n = 1
      INSERT INTO t VALUES (3, 'c')
      GO
      """
    When it is parsed
    Then the parsed values of "t" are [["2", "b"], ["3", "c"]]
    And the notes are [["broken", 1, "dropped: a row starts here and never ends", "(1, NOW(\n", null], ["skipped", 3, "never run, so what it changes is not in the rows", "UPDATE t SET n = 1\n", null]]
    And the dialect is "mssql"

  Scenario: A value whose quote closes only after the next statement is kept as it is written
    Given the dump holding "INSERT INTO t VALUES (1,'a'b, 2);\nINSERT INTO t VALUES (3,'x');\n"
    When it is parsed
    Then the parsed values of "t" are [["1", "'a'b", "2"], ["3", "x"]]
    And there are no notes
