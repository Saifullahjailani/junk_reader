Feature: One file to read, as a Source
  Its name is that of the data, without what it is packed in. A preview reads only its
  start, and never ends with half a character.

  Scenario Outline: The name of <file> without its packing is <plain>
    Then the plain name of "<file>" is "<plain>"

    Examples:
      | file            | plain          |
      | Dump.SQL.tar.gz | Dump.SQL       |
      | users.csv.tgz   | users.csv      |
      | leak.7z         | leak           |
      | users.csv.lz    | users.csv      |
      | users.csv.Z     | users.csv      |
      | users.csv.zst   | users.csv      |
      | a.csv.gz.bz2    | a.csv          |
      | 2023.users.csv  | 2023.users.csv |

  Scenario Outline: A source in "<file>" packed as <layers> has the file name <file name>
    Given users.csv packed as "<layers>" in "<file>"
    Then its file name is "<file name>"
    And its name is "<name>"

    Examples:
      | layers   | file           | file name      | name      |
      | none     | 2023.Users.CSV | 2023.Users.CSV | 2023.Users |
      | gzip     | Users.csv.gz   | Users.csv      | Users     |
      | gzip     | .gz            | .gz            | .gz       |
      | zip+gzip | dump.zip       | users.csv      | users     |
      | gzip+tar | dump.tgz       | users.csv      | users     |
      | zip+cpio | dump.zip       | users.csv      | users     |

  Scenario: A source of a file in a folder of an archive
    Given an archive "dump.zip" holding:
      | name              | size |
      | data/users.csv.gz | 40   |
      | data/cities.csv   | 15   |
    Then its file name is "users.csv"
    And the file name of its member "data/cities.csv" is "cities.csv"

  Scenario Outline: A preview of <content> ends at <most> bytes
    Given a file "users.csv" holding <content>
    When its first <most> bytes are opened
    Then the data is <start>
    And the preview is <cut>

    Examples:
      | content                  | most | start                | cut     |
      | b"abcd"                  | 3    | b"abc"               | cut     |
      | b"abc"                   | 3    | b"abc"               | not cut |
      | b"abc"                   | 5    | b"abc"               | not cut |
      | b"ab\xc3\xa9"            | 3    | b"ab"                | cut     |
      | b"a\xe2\x82\xacb"        | 3    | b"a"                 | cut     |
      | b"a\xf0\x9f\x98\x80b"    | 4    | b"a"                 | cut     |
      | b"a\xc3\xa9b"            | 3    | b"a"                 | cut     |
      | b"a\xf0\x9f\x98\x80b"    | 5    | b"a\xf0\x9f\x98\x80" | cut     |
      | b"abcd"                  | 1    | b"a"                 | cut     |
      | b"\xc3\xa9"              | 1    | b""                  | cut     |

  Scenario: A preview of a packed file is of its data
    Given users.csv packed as "gzip"
    When its first 10 bytes are opened
    Then the data is b"id,name\n1,"
    And the preview is cut

  Scenario Outline: An encoding chosen as <chosen> is <name>
    Given users.csv packed as "none"
    When its encoding is found with "<chosen>" chosen
    Then the encoding is "<name>", as chosen

    Examples:
      | chosen  | name      |
      | latin-1 | iso8859-1 |
      | UTF8    | utf-8     |
      | cp1252  | cp1252    |
      | utf_16  | utf-16    |

  Scenario Outline: An encoding <chosen> that Python doesn't know is refused
    Given users.csv packed as "none"
    When its encoding is found with "<chosen>" chosen
    Then it is refused with "<why>"

    Examples:
      | chosen  | why                       |
      | klingon | unknown encoding: klingon |
      | hex     | is not a text encoding    |

  Scenario: An encoding with a NUL in its name is refused
    Given users.csv packed as "none"
    When its encoding is found with the Python string "utf-8\x00" chosen
    Then it is refused with "unknown encoding: 'utf-8\x00'"

  Scenario Outline: An encoding <chosen> that is in no file is refused, not read as no rows
    Given users.csv packed as "none"
    When its encoding is found with "<chosen>" chosen
    Then it is refused with "is not an encoding of files"

    Examples:
      | chosen    |
      | idna      |
      | undefined |
      | punycode  |

  Scenario Outline: The encoding of a file packed as <layers> is found in <where>
    Given users.csv packed as "<layers>"
    And finding an encoding is watched
    When its encoding is found<preview>
    Then it was found in <where>
    And what the start declares was found in the start of the data

    Examples:
      | layers | preview                  | where                          |
      | none   |                          | the file, with its size        |
      | none   | , of its first 10 bytes  | the data from its start        |
      | gzip   |                          | the data from its start        |
      | zip    |                          | the data from its start        |

  Scenario Outline: The lines of data packed as <layers>, in the encoding found
    Given users.csv packed as "<layers>"
    When its lines are read in the encoding found
    Then the encoding found is "utf-8"
    And the lines are ["id,name\n", "1,alice\n", "2,bob\n"]

    Examples:
      | layers   |
      | none     |
      | gzip     |
      | zip+gzip |

  Scenario: The encoding of a file that isn't UTF-8 is found in it
    Given a file "users.csv" holding b"id,name\n1,caf\xe9\n"
    When its lines are read in the encoding found
    Then the encoding found is "cp1252"
    And the lines are ["id,name\n", "1,café\n"]
