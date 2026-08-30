Feature: A file is opened and its reader found

  Scenario: The reader is found by the file's ending
    Given a file "t.rows" with:
      """
      {"a": 1}
      """
    When it is read
    Then the reader is "rows"
    And the rows of "t" are [{"_line": 1, "a": "1"}]
    And found "encoding" is "utf-8"
    And it was packed as null and its member is null

  Scenario: The reader is found by the first bytes, when the ending tells nothing
    Given a file "t.data" with:
      """
      #rows
      {"a": 1}
      """
    When it is read
    Then the reader is "rows"
    And the rows of "t" are [{"_line": 2, "a": "1"}]

  Scenario: The reader may be chosen
    Given a file "t.csv" with:
      """
      {"a": 1}
      """
    When it is read with {"reader": "rows", "table": "people"}
    Then the reader is "rows"
    And the rows of "people" are [{"_line": 1, "a": "1"}]

  Scenario: A packed file is read unpacked, its reader found by its name inside
    Given a gzipped file "t.rows.gz" with:
      """
      {"a": 1}
      """
    When it is read
    Then the reader is "rows"
    And it was packed as "gzip" and its member is null
    And the rows of "t" are [{"_line": 1, "a": "1"}]

  Scenario Outline: The file of an archive is the largest of data, or the one chosen
    Given a zip file "a.zip" holding {"README": "about it, longer than any of the others", "data/a.rows": "{\"a\": 1}\n", "data/b.rows": "{\"b\": 2}\n{\"b\": 3}\n"}
    When it is read with <options>
    Then it was packed as "zip" and its member is "<member>"
    And the tables are ["<table>"]

    Examples:
      | options                    | member      | table |
      | {}                         | data/b.rows | b     |
      | {"member": "data/a.rows"} | data/a.rows | a     |


  Scenario: A reader whose read() is no generator is a TypeError
    Given a file "t.listed" holding "a\n"
    Then reading it with {} is a TypeError

  Scenario: A file asked for in what is no archive is refused
    Given a file "t.csv" holding "a,b\n1,2\n"
    When it is read with {"member": "other.csv"}
    Then reading is refused with "it is no archive, so it has no file 'other.csv'"

  Scenario: A file asked for in a gzip, which holds one file and no names, is refused
    Given a file "t.csv.gz" gzipped from "a,b\n1,2\n"
    When it is read with {"member": "t.csv"}
    Then reading is refused with "it is no archive, so it has no file 't.csv'"

  Scenario Outline: Bytes that are no text are refused, unless CSV is asked for: <name>
    Given a file "<name>" of 100000 random bytes
    When it is read
    Then reading is refused with "it looks like no text, but a binary file"
    When it is read with {"reader": "csv"}
    Then reading was not refused

    Examples:
      | name       |
      | upload.zip |
      | photo.png  |
      | data.csv   |

  Scenario: A text with NUL padding is text
    Given a file "t.csv.gz" gzipped from b"a,b\n" + b"x\x00\x00\x00,1\n" * 200
    When it is read
    Then "t" read 200 rows and kept 200

  Scenario Outline: An option the reader doesn't have, or a wrong one, is a TypeError
    Given a file "t.rows" with:
      """
      {"a": 1}
      """
    Then reading it with <options> is a TypeError

    Examples:
      | options                   |
      | {"color": "red"}          |
      | {"keep": -1}              |
      | {"keep": "many"}          |
      | {"on_issue": "print"}     |
      | {"resume_from": [1]}      |
      | {"resume_from": "x"}      |
      | {"encoding": "utf\u0000"} |
      | {"encoding": 8}           |
      | {"table": 8}              |
      | {"reader": "nope"}        |
      | {"reader": ["csv"]}       |
      | {"member": 8}             |
      | {"most_bytes": 0}         |
      | {"most_bytes": true}      |
      | {"most_bytes": 1.5}       |
      | {"most_bytes": 1180591620717411303424} |

  Scenario: A file with no rows is refused at the end of its rows
    Given a file "t.rows" with:
      """
      # nothing
      """
    Then iterating it to its end is refused with "there are no rows in it"

  Scenario: A stream left early closes the file
    Given a file "t.rows" with:
      """
      {"a": 1}
      {"a": 2}
      """
    When 1 row is taken and the stream is closed
    Then the reader closed the file, with the tables so far ["t"]

  Scenario Outline: A preview of <most> bytes is a TypeError, not all of the file
    Given a file "t.rows" with:
      """
      {"a": 1}
      """
    Then reading it with {"most_bytes": <most>} is a TypeError

    Examples:
      | most |
      | 0    |
      | -1   |

  Scenario Outline: A preview of <most> bytes tells whether the file was cut
    Given a file "a.csv" with:
      """
      id,name,city
      0,name number 0,Paris
      1,name number 1,Paris
      """
    When it is read with {"most_bytes": <most>}
    Then the column "city" of "a" is <cities>
    And the stream <is> cut

    Examples:
      | most | cities             | is     |
      | 30   | ["P"]              | is     |
      | 54   | ["Paris", "Par"]   | is     |
      | 57   | ["Paris", "Paris"] | is not |
      | 1000 | ["Paris", "Paris"] | is not |

  Scenario: A whole file is not cut
    Given a file "a.csv" with:
      """
      id
      1
      """
    When it is read
    Then the stream is not cut

  Scenario Outline: A reader of another package that fails to load is left out, with a warning
    Given a reader of another package that fails to load with <error>
    Then loading the readers warns "the reader 'broken' \(broken_package.reader:Reader\) was left out", and the others are there

    Examples:
      | error                                  |
      | ImportError("a module that isn't there") |
      | SyntaxError("invalid syntax")          |
      | KeyError("x")                          |

  Scenario Outline: An error of the system while a reader loads passes, each time
    Given a reader of another package that fails to load with <error>
    Then loading the readers fails each time with <kind>
    And once they load, every reader is there

    Examples:
      | error                                         | kind        |
      | MemoryError()                                 | MemoryError |
      | OSError(errno.EMFILE, "Too many open files")  | OSError     |

  Scenario: The module of the readers is not hidden by the decorator of the same name
    Then "junk_reader.readers.base" is a module, with the decorator and the base class of the package

  Scenario: The issues kept are taken, and their counts and limit go on
    Given a file "t.rows" with:
      """
      {"a": 1}
      !note
      !note
      {"a": 2}
      !note
      {"a": 3}
      """
    When it is read with {"keep": 2}, its issues taken after each row
    Then the issues taken are [[], [[2, "broken"], [3, "broken"]], []]
    And the issue counts of "t" are {"broken": 3}
    And there are no issues left

  Scenario: The issues of a CSV file are taken too
    Given a file "a.csv" with:
      """
      a,b
      1
      2,3,4
      5
      """
    When it is read with {"keep": 1}, its issues taken after each row
    Then the issues taken are [[[2, "short"]], [[3, "long"]], []]
    And the issue counts of "a" are {"short": 2, "long": 1}
    And there are no issues left

  Scenario: Readers loaded by many threads at once are all there for each
    Given a reader of another package that takes a while to load
    When 4 threads load the readers at once
    Then each thread has every reader, that one too

  Scenario: Streams read in parallel threads give what each gives alone
    Given files of every kind
    When they are read by 8 threads at once, 3 times each
    Then each reading is as the reading of that file alone

  Scenario: Every public name says what it is
    Then every public name and method has a docstring and type hints
