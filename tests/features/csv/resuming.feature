Feature: A CSV stream goes on from the exact line it was at
  The start of the file is read again for the header and how the file is written; the
  rows go on from the line after the last one taken, with what was learnt of them.

  Background:
    Given a file "t.csv" made of "\nlogin;mail;Mail\n\n" + rows("user{n};u{n}@example.org;+1 202 555 01{n}\n", 10, 19) + "ann@example.com\n\n  \nbob;\"two\nlines\";x;y\nlogin;mail;Mail\ncarl;\"never closed;z\n" + rows("{n};b;c\n", 1, 300) + "dan\xe9;d\n"

  Scenario Outline: Read in two parts after <count> rows, the rows, tables and issues are those read at once
    When <count> rows are read and its place is kept
    And it is read on from there
    Then the rows read in two parts are those read at once, and so are the tables

    Examples:
      | count |
      | 1     |
      | 5     |
      | 10    |
      | 11    |
      | 12    |
      | 13    |
      | 200   |
      | 313   |
      | 314   |

  Scenario: The place is the last line of the last row given, which may be of several lines
    When 12 rows are read and its place is kept
    And it is read on from there
    Then the place is at line 18
    And the rows read on from there are on lines [20] + rows from 21 to 321
    And before its first row, the stream read on from there is at the place it went on from
    And at its end, the stream read on from there is at line 321

  Scenario: At the end of the file, the place is its last line
    When 314 rows are read and its place is kept
    And it is read on from there
    Then the place is at line 321
    And the rows read on from there are on lines []
    And at its end, the stream read on from there is at line 321

  Scenario: Before the first row, the place is to read all again
    When 0 rows are read and its place is kept
    And it is read on from there
    Then the place is to read all again, passing over 0 rows
    And the rows read in two parts are those read at once, and so are the tables

  Scenario Outline: A file without a header goes on without its first row once more
    Given a file "n.csv" holding "1,Ada\n\n2,Bob\n3,Cy\n"
    And the reader's options {"has_header": false, "pad_by": "<pad_by>"}
    When 1 rows are read and its place is kept
    And it is read on from there
    Then the rows read on from there are on lines [3, 4]
    And the rows read in two parts are those read at once, and so are the tables

    Examples:
      | pad_by   |
      | shape    |
      | position |

  Scenario: Every issue is counted once, and those kept are the first of each kind
    Given the reader's options {"keep": 1}
    When 11 rows are read and its place is kept
    And it is read on from there
    Then the rows read in two parts are those read at once, and so are the tables

  Scenario Outline: Lines that a stray quote read on over are read alone, also going on after <count> rows
    Given a file "q.csv" holding 'a,b\n1,"x\n2,a",b,"c\nd",e\n3,f\n'
    When <count> rows are read and its place is kept
    And it is read on from there
    Then the rows read in two parts are those read at once, and so are the tables
    And the rows read on from there are on lines <lines>

    Examples:
      | count | lines     |
      | 1     | [3, 4, 5] |
      | 2     | [4, 5]    |
