Feature: A SQL dump made to be hard to read takes memory as its statements do
  A small packed dump may unpack to long names, long rows and many tables. Reading it
  stays within a bounded memory, whatever the regex engine or a table would hold.

  Scenario Outline: A long quoted name takes no more memory than its text
    Given a file "a.sql.gz" gzipped from <dump>
    When it is read in a process of its own
    Then that process took at most 150 MB

    Examples:
      | dump                                                                          |
      | "INSERT INTO `" + "a" * 1000000 + "` VALUES (1);\\n"                           |
      | 'INSERT INTO "' + "a" * 1000000 + '" VALUES (1);\\n'                           |
      | "CREATE TABLE `" + "a" * 1000000 + "` (a int);\\nINSERT INTO `x` VALUES (1);\\n" |
      | "CREATE TABLE t (`" + "a" * 1000000 + "` int);\\nINSERT INTO t VALUES (1);\\n"   |
      | "INSERT INTO t (" + "a" * 1000000 + ") VALUES (1);\\n"                         |

  Scenario: The values of a row past the most it keeps are kept as they are written
    Given the limit readers.sql.parser.MOST_VALUES is 2
    And a file "a.sql" with:
      """
      INSERT INTO t VALUES (1, 'a', 3, 'x,y', NULL), (4, 'b');
      """
    When it is read
    Then the rows of "t" are [{"_line": 1, "column_1": "1", "column_2": "a", "column_3": "3, 'x,y', NULL"}, {"_line": 1, "column_1": "4", "column_2": "b"}]
    And the issue counts of "t" are {"long": 1, "short": 1}

  Scenario: A row of a million values takes memory as a few thousand do
    Given a file "a.sql.gz" gzipped from "INSERT INTO t VALUES (" + "1," * 1000000 + "1), (2);\n"
    When it is read in a process of its own
    Then that process took at most 200 MB
    And the issue counts of "t" are {"long": 2, "short": 1}

  Scenario: The columns of a CREATE TABLE past the most a table has are only counted
    Given the limit tables.MAX_COLUMNS is 2
    And a file "a.sql" with:
      """
      CREATE TABLE t (a int, b int, c int, d int);
      INSERT INTO t VALUES (1, 2, 3, 4);
      """
    When it is read
    Then the rows of "t" are [{"_line": 2, "a": "1", "b": "2"}]
    And the extras of "t" are [["3", "4"]]
    And the "header" issue of "t" was "c int, d int" and is kept
    And the issue counts of "t" are {"header": 1, "long": 1}

  Scenario Outline: A line without its ";" doesn't take in the INSERT after it
    Given a file "a.sql" holding "INSERT INTO t VALUES (1);\n<junk>\nINSERT INTO t VALUES (2);\nINSERT INTO t VALUES (3);\n"
    When it is read
    Then the column "column_1" of "t" is ["1", "2", "3"]
    And the "broken" issue of "t" holds "<junk>" and is dropped

    Examples:
      | junk        |
      | hello world |
      | SELECT 1    |
      | a,b         |

  Scenario: A function's body may hold lines that start an INSERT
    Given a file "a.sql" with:
      """
      CREATE FUNCTION f() RETURNS trigger AS 'BEGIN
      INSERT INTO log VALUES (1);
      END' LANGUAGE plpgsql;
      INSERT INTO t VALUES (2);
      """
    When it is read
    Then the tables are ["t"]
