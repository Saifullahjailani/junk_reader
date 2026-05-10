Feature: The rows of a messy CSV file, each repaired or dropped, and why
  Every row is kept unless it is blank or the header once more. What is wrong with a
  row is noted as an issue, with the row as the file has it and as it is kept.

  Scenario: A clean file has no issues
    Given a file "file.csv" holding 'id,name\n1,"Smith, J"\r\n2,"two\nlines"\n3,\n'
    When it is read
    Then the columns of "file" are ["id", "name"]
    And the rows of "file" are [{"_line": 2, "id": "1", "name": "Smith, J"}, {"_line": 3, "id": "2", "name": "two\nlines"}, {"_line": 5, "id": "3"}]
    And there are no issues
    And "file" read 3 rows and kept 3

  Scenario Outline: The separator <delimiter> is found
    Given a file "t.csv" made of "email<delimiter>name<delimiter>city" + rows("\nuser{n}@example.com<delimiter>Name {n}<delimiter>Paris", 0, 8)
    When it is read
    Then found "delimiter" is "<delimiter>"
    And the columns of "t" are ["email", "name", "city"]
    And "t" read 9 rows and kept 9

    Examples:
      | delimiter |
      | ,         |
      | ;         |
      | \t        |
      | \|        |
      | :         |

  Scenario: A file of one column
    Given a file "t.csv" with:
      """
      email
      a@example.com
      b@example.com
      """
    When it is read
    Then the columns of "t" are ["email"]
    And the column "email" of "t" is ["a@example.com", "b@example.com"]
    And found "delimiter" is null
    And there are no issues

  Scenario: A separator that is given wins over the one found
    Given a file "t.csv" holding "a,b;c\n1,2;3\n"
    When it is read with {"delimiter": ";"}
    Then the columns of "t" are ["a_b", "c"]
    And the rows of "t" are [{"_line": 2, "a_b": "1,2", "c": "3"}]

  Scenario: A file without a header
    Given a file "t.csv" holding "1,Ada\n2,Bob\n"
    When it is read with {"has_header": false}
    Then the columns of "t" are ["column_1", "column_2"]
    And the headers of "t" are [{"original": null, "fixed": "column_1"}, {"original": null, "fixed": "column_2"}]
    And the rows of "t" are [{"_line": 1, "column_1": "1", "column_2": "Ada"}, {"_line": 2, "column_1": "2", "column_2": "Bob"}]

  Scenario Outline: Whether the first row is a header is found when it isn't known
    A sample of blank lines only has no separator to find.
    Given a file "t.csv" made of <content>
    When it is read with {"has_header": null}
    Then found "has_header" is <found>
    And the columns of "t" are <columns>
    And "t" read <read> rows and kept <kept>

    Examples:
      | content                                               | found | columns                                        | read | kept |
      | "id,age\\n1,30\\n2,41\\n3,29\\n"                          | true  | ["id", "age"]                                  | 3    | 3    |
      | "\\n\\n,\\nid,age\\n1,30\\n2,41\\n3,29\\n"                   | true  | ["id", "age"]                                  | 6    | 3    |
      | "\\n" * 300 + "id,age\\n1,30\\n2,41\\n"                   | true  | ["id_age"]                                     | 302  | 2    |
      | "id,age\r1,30\r2,41\r3,29\r"                          | true  | ["id", "age"]                                  | 3    | 3    |
      | "age\\n30\\n41\\n29\\n"                                   | true  | ["age"]                                        | 3    | 3    |
      | 'id;name\\n1;"Smith; J"\\n2;"never closed\\n3;Ada\\n'     | true  | ["id", "name"]                                 | 3    | 3    |
      | "a,b\\n"                                               | true  | ["a", "b"]                                     | 0    | 0    |
      | "1,30\\n2,41\\n3,29\\n"                                  | false | ["column_1", "column_2"]                       | 3    | 3    |
      | "30\\n41\\n29\\n"                                        | false | ["column_1"]                                   | 3    | 3    |
      | "1,Ada,2026-01-01\\n2,Bob,2026-01-02\\n"                | false | ["column_1", "column_2", "column_3"]           | 2    | 2    |
      | "id,photo\\n1,abc\\n2," + "A" * 140000 + "\\n3,def\\n"    | true  | ["id", "photo"]                                | 3    | 3    |

  Scenario: A header of text columns can't be told from a row, so it is kept as one
    Given a file "t.csv" holding "name,city\nAda,Paris\nBob,Rome\nCharlotte,Oslo\n"
    When it is read with {"has_header": null}
    Then the columns of "t" are ["column_1", "column_2"]
    And the column "column_1" of "t" is ["name", "Ada", "Bob", "Charlotte"]

  Scenario: Short, long and blank rows
    Given a file "t.csv" holding "a,b,c\n1,2,3\n4\n\n5,6,7,8,9\n,,\n1,2,3,,\n"
    When it is read
    Then the rows of "t" are [{"_line": 2, "a": "1", "b": "2", "c": "3"}, {"_line": 3, "a": "4"}, {"_line": 5, "a": "5", "b": "6", "c": "7"}, {"_line": 7, "a": "1", "b": "2", "c": "3"}]
    And the extras of "t" are [null, null, ["8", "9"], null]
    And the issue counts of "t" are {"short": 1, "long": 1, "blank": 2}
    And "t" read 6 rows and kept 4
    And the issues of "t" are [[3, "short", "2 missing values left empty"], [4, "blank", "dropped"], [5, "long", "2 values more than columns, kept in extra"], [6, "blank", "dropped"]]
    And the "short" issue on line 3 had "4\n" and has ["4", null, null]
    And the "blank" issue on line 4 had "\n" and has null
    And the "long" issue on line 5 had "5,6,7,8,9\n" and has ["5", "6", "7", "8", "9"]

  Scenario: Columns are named, and the header given once more is dropped
    Given a file "t.csv" holding "id,,ID,id_2,_line\n1,2,3,4,5\nid,,ID,id_2,_line\n"
    When it is read
    Then the columns of "t" are ["id", "column_2", "id_2", "id_2_2", "line"]
    And "t" read 2 rows and kept 1
    And the issue counts of "t" are {"header": 4}
    And the issues of "t" are [[1, "header", "column 2 has no name, now column_2"], [1, "header", "one more column id, now id_2"], [1, "header", "one more column id_2, now id_2_2"], [3, "header", "the header once more, dropped"]]
    And the issues of "t" dropped [false, false, false, true]
    And the "header" issue on line 3 had "id,,ID,id_2,_line\n" and has null

  Scenario: The header given once more is only dropped when it is the same
    Given a file "t.csv" holding "id,name\n1,a\nID,NAME\n id , name \n"
    When it is read
    Then the column "id" of "t" is ["1", "ID"]
    And the issues of "t" are [[4, "header", "the header once more, dropped"]]

  Scenario: Column names are latinized, and their originals are known
    Given a file "t.csv" holding " Имя клиента ;E-Mail;prÃ©nom\n1;2;3\n"
    When it is read
    Then the headers of "t" are [{"original": " Имя клиента ", "fixed": "imia_klienta"}, {"original": "E-Mail", "fixed": "e_mail"}, {"original": "prÃ©nom", "fixed": "prenom"}]
    And there are no issues

  Scenario Outline: A broken quote breaks one row only
    Given a file "t.csv" made of 'a,b,c\n1,y,z\n<line>\n3,"ok, fine",z\n4,y,z\n'
    When it is read
    Then the column "a" of "t" is ["1", "2", "3", "4"]
    And the column "b" of "t" is ["y", <b>, "ok, fine", "y"]
    And the column "c" of "t" is ["z", "x", "z", "z"]
    And the issue counts of "t" are {"quotes": 1}
    And the issues of "t" are [[3, "quotes", "a quote that never closes, or closes too early, kept as text"]]
    And the "quotes" issue on line 3 had <before> and has ["2", <b>, "x"]

    Examples:
      | line                   | b                          | before                                |
      | 2,"never closed,x      | "\"never closed"           | "2,\"never closed,x\\n"                 |
      | 2,"O"Brien",x          | "O\"Brien"                 | "2,\"O\"Brien\",x\\n"                   |
      | 2,"said ""hi"" to"me,x | "\"said \"\"hi\"\" to\"me" | "2,\"said \"\"hi\"\" to\"me,x\\n"        |

  Scenario: Two stray quotes don't join the lines between them
    Given a file "t.csv" holding 'a,b\n1,"x\n2,y",z\n3,w\n'
    When it is read
    Then the rows of "t" are [{"_line": 2, "a": "1", "b": "\"x"}, {"_line": 3, "a": "2", "b": "y\""}, {"_line": 4, "a": "3", "b": "w"}]
    And the issue counts of "t" are {"quotes": 1, "long": 1}
    And the "quotes" issue on line 2 had "1,\"x\n" and has ["1", "\"x"]

  Scenario: A quote in a value that isn't quoted is text
    Given a file "t.csv" holding 'a,b\n1,5" tall\n2,"x"\n'
    When it is read
    Then the column "b" of "t" is ["5\" tall", "x"]
    And there are no issues

  Scenario: A backslash that escapes nothing stays
    Given a file "t.csv" with:
      """
      id,path,note
      1,"C:\Users\ann",x\,y
      2,"a \"b\" \\",c\,d
      3,\N,d\,e
      4,C:\temp\bin,f\,g
      """
    When it is read
    Then found "escapechar" is "\\"
    And the column "path" of "t" is ["C:\\Users\\ann", "a \"b\" \\", "\\N", "C:\\temp\\bin"]
    And the column "note" of "t" is ["x,y", "c,d", "d,e", "f,g"]

  Scenario: A value of very many lines is one value
    Given a file "t.csv" made of 'id,v\n1,"' + rows("line {n}\n", 0, 1498) + 'line 1499"\n2,b\n'
    When it is read
    Then the values of "v" in "t" are made of [rows("line {n}\n", 0, 1498) + "line 1499", "b"]
    And there are no issues

  Scenario: A quote that would take in a thousand lines that look like rows is a stray one
    Given a file "t.csv" made of 'id,v\n1,"a\n' + rows("{n},b\n", 0, 1499) + '2,b"\n'
    When it is read
    Then "t" read 1502 rows and kept 1502
    And the issue counts of "t" are {"quotes": 1}
    And the "quotes" issue on line 2 had "1,\"a\n" and has ["1", "\"a"]

  Scenario: A quote whose value would fill the memory is a stray one
    Given rows of quotes over lines of at most 100 characters
    And a file "t.csv" made of 'a,b,c\n1,"' + "x\n" * 100 + '",y\n'
    When it is read
    Then "t" read 101 rows and kept 101
    And the issue counts of "t" are {"quotes": 2, "short": 101}
    And the "quotes" issue on line 2 had "1,\"x\n" and has ["1", "\"x", null]
    And the "quotes" issue on line 102 had "\",y\n" and has ["\"", "y", null]

  Scenario: A stray quote before many rows that don't look like the header takes little memory
    Given a file "t.csv" made of 'a,b\n1,"x\n' + rows("{n}," + "b," * 300 + "c\n", 1, 30000)
    When it is read in less than 64 MB
    Then "t" read 30001 rows and kept 30001
    And the issue counts of "t" are {"quotes": 1, "long": 30000}

  Scenario: Lines that a stray quote read on over are read alone, so each is read twice at most
    Given a file "t.csv" made of 'a,b\n1,"x\n' + rows('{n},a",b,"c\n', 1, 20000)
    When it is read in less than 3 seconds
    Then "t" read 20001 rows and kept 20001
    And the issue counts of "t" are {"quotes": 20001, "long": 20000}

  Scenario: The lines read first, to find how the file is written, take little memory
    Given a file "t.csv" made of "a,b\n" + rows("{n}," + "x" * 100000 + "\n", 1, 200)
    And the reader's options {"encoding": "utf-8"}
    When it is read in less than 12 MB
    Then "t" read 200 rows and kept 200

  Scenario: Values are trimmed of the spaces around them
    Given a file "t.csv" holding 'a,b\n1, x \n2,"\ty\xa0"\n3,  \n4,a b\n'
    When it is read
    Then the column "b" of "t" is ["x", "y", null, "a b"]
    And there are no issues

  Scenario: A row of spaces that can't be seen is no blank row, but has no values
    Given a file "t.csv" holding "a,b\n\u200b,\ufeff\n1,2\n"
    When it is read
    Then the rows of "t" are [{"_line": 2}, {"_line": 3, "a": "1", "b": "2"}]
    And there are no issues

  Scenario: NUL is taken out, and mojibake repaired, each noted
    Given a file "t.csv" holding "a\x00,b\n1,x\x00y\n2,cafÃ©\n"
    When it is read with {"trim": false}
    Then the rows of "t" are [{"_line": 2, "a": "1", "b": "xy"}, {"_line": 3, "a": "2", "b": "café"}]
    And the issues of "t" are [[1, "unreadable", "NUL characters removed"], [2, "unreadable", "NUL characters removed"], [3, "encoding", "utf-8 that was read as cp1252 read as utf-8"]]

  Scenario: A NUL is shown in the row an issue has
    Given a file "t.csv" holding "a,b\n1\x00\n"
    When it is read
    Then the "short" issue on line 2 had "1\\x00\n" and has ["1", null]

  Scenario Outline: Text that is right is left alone, and text read as Latin-1 is repaired
    Given a file "t.csv" made of "a,b\n1," + "<text>" + "\n2," + "<text>".encode().decode("latin-1") + "\n"
    When it is read
    Then the column "b" of "t" is ["<text>", "<text>"]
    And the issues of "t" are [[3, "encoding", "utf-8 that was read as cp1252 read as utf-8"]]

    Examples:
      | text   |
      | café   |
      | NÃO    |
      | Ærø    |
      | Привет |
      | 日本   |
      | €5     |

  Scenario: Values are kept as they are when they aren't to be trimmed
    Given a file "t.csv" holding "a,b\n 1 ,2\n3,\n"
    When it is read with {"delimiter": ",", "trim": false}
    Then the rows of "t" are [{"_line": 2, "a": " 1 ", "b": "2"}, {"_line": 3, "a": "3"}]

  Scenario: Every issue is counted, but only the first of each kind are kept
    Given a file "t.csv" made of "a,b\n" + "1\n" * 50
    When it is read with {"keep": 5, "delimiter": ","}
    Then "t" read 50 rows and kept 50
    And the issue counts of "t" are {"short": 50}
    And 5 issues are kept

  Scenario Outline: A file without rows is refused
    Given a file "t.csv" holding <content>
    When it is read
    Then reading is refused with "there are no rows in it"

    Examples:
      | content  |
      | ""       |
      | "\\n\\n"   |
      | ",\\n  \\n" |

  Scenario: A line as long as the memory allows
    Given lines of at most 100 characters
    And a file "t.csv" made of "a,b\n1," + "x" * 90 + "\n"
    When it is read
    Then "t" read 1 rows and kept 1

  Scenario: A line that would fill the memory is refused
    Given lines of at most 100 characters
    And a file "t.csv" made of "a,b\n1," + "x" * 100 + "\n"
    When it is read
    Then reading is refused with "line 2 has more than 100 characters"

  Scenario: A line longer than 8,388,608 characters is refused
    Given a file "a.csv.gz" gzipped from "a\n" + "b" * 8400000 + "\n"
    When it is read
    Then reading is refused with "line 2 has more than 8,388,608 characters"

  Scenario: The columns of a header past the most a table has go to the extra values
    Given the limit tables.MAX_COLUMNS is 2
    And a file "t.csv" with:
      """
      a,b,c,d
      1,2,3,4
      """
    When it is read
    Then the rows of "t" are [{"_line": 2, "a": "1", "b": "2"}]
    And the extras of "t" are [["3", "4"]]
    And the issues of "t" are [[1, "header", "2 columns past 2 columns: their values go to extra"], [2, "long", "2 values more than columns, kept in extra"]]
