Feature: Which file of an archive is read
  When nobody chose one, it is the largest data file of an archive that can be read
  twice, and the first data file of one that is read once. Junk of macOS and Windows,
  and notes as README, are passed over.

  Scenario Outline: The largest data file of a <kind> is read, or the one asked for
    Given an archive "leak.<kind>" holding:
      | name                 | size |
      | __MACOSX/._users.csv | 10   |
      | README               | 800  |
      | notes.pdf            | 4000 |
      | data/cities.csv      | 15   |
      | data/users.csv       | 40   |
    When it is opened
    Then the member is "data/users.csv"
    And the chosen file is "data/users.csv"
    When "data/cities.csv" in it is opened
    Then the data is that of "data/cities.csv"
    When "nope.csv" in it is opened
    Then it is refused with "no file 'nope.csv'"

    Examples:
      | kind |
      | zip  |
      | 7z   |
      | cpio |

  Scenario: A tar is read once: its first data file is read
    Given an archive "a.tar" holding:
      | name   | size |
      | README | 800  |
      | a.csv  | 10   |
      | b.csv  | 40   |
    When it is opened
    Then the member is "a.csv"
    When "b.csv" in it is opened
    Then the data is that of "b.csv"

  Scenario Outline: A <kind> without data files says which one to choose, as a tar does
    Given an archive "a.<kind>" holding:
      | name      | size |
      | notes.pdf | 40   |
      | README    | 1    |
    When it is opened
    Then it is refused with "the archive holds no data file junk-reader knows by its name; choose one (notes.pdf)"
    When "notes.pdf" in it is opened
    Then the data is that of "notes.pdf"

    Examples:
      | kind |
      | zip  |
      | 7z   |

  Scenario: A zip with only a folder is empty
    Given an archive "a.zip" holding:
      | name    | size |
      | folder/ | 0    |
    When it is opened
    Then it is refused with "the zip file is empty"
    When "x.csv" in it is opened
    Then it is refused with "the zip file is empty"

  Scenario: An empty zip is refused
    Given an archive "a.zip" holding:
      | name | size |
    When it is opened
    Then it is refused with "the zip file is empty"

  Scenario: A tar without data files says which one to choose
    Given an archive "a.tar" holding:
      | name      | size |
      | notes.pdf | 4    |
      | README    | 1    |
    When it is opened
    Then it is refused with "the archive holds no data file junk-reader knows by its name; choose one (notes.pdf)"

  Scenario: A tar of junk holds no files
    Given an archive "a.tar" holding:
      | name             | size |
      | __MACOSX/._a.csv | 1    |
    When it is opened
    Then it is refused with "the archive holds no files"

  Scenario: A tar without the file asked for
    Given an archive "a.tar" holding:
      | name      | size |
      | users.csv | 22   |
    When "nope.csv" in it is opened
    Then it is refused with "no file 'nope.csv' in the archive"

  Scenario: An archive in an archive, with no data file in it
    Given an archive "outer.zip" holding:
      | name   | size | in         |
      | README | 1    | inner.cpio |
    When it is opened
    Then it is refused with "the cpio archive holds no data file junk-reader knows by its name"

  Scenario Outline: A tar in a <kind> without data files says to unpack it
    Given an archive "a.<kind>" holding:
      | name      | size | in         |
      | notes.md  | 1    |            |
      | users.dat | 30   | export.tar |
    When it is opened
    Then it is refused with "export.tar holds no data file junk-reader knows by its name: unpack it to choose one (users.dat)"

    Examples:
      | kind |
      | zip  |
      | 7z   |

  Scenario: Names that are no UTF-8 can be chosen as they are listed
    Given a cpio whose names are no UTF-8
    When it is listed
    Then the listed names are ["caf\\xe9.csv", "caf\\xe8.csv"]
    When it is opened
    Then the data is the CSV
    When "caf\xe9.csv" in it is opened
    Then the data is b"x\n"

  Scenario: A tar of latin-1 names
    Given a latin-1 tar holding "café.csv"
    When it is listed
    Then the listed names are ["caf\\xe9.csv"]
    When "caf\xe9.csv" in it is opened
    Then the data is the CSV
