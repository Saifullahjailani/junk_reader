Feature: The files of an archive, to choose from
  Junk is not listed. A listing is not complete past MAX_LISTED files, or, in an archive
  that is read through, past the files that begin in its first LIST_BYTES.

  Scenario Outline: A <kind> read by libarchive lists its file
    Given an archive "users.<kind>" holding:
      | name      | size |
      | users.csv | 22   |
    When it is listed
    Then the listed files are [{"name": "users.csv", "size": 22, "data": true}]
    And the listing is complete

    Examples:
      | kind    |
      | 7z      |
      | cpio    |
      | cpio.gz |
      | ar      |
      | xar     |

  Scenario: Each file is told to be data or not
    Given an archive "a.zip" holding:
      | name                 | size |
      | __MACOSX/._users.csv | 10   |
      | README               | 800  |
      | docs/LICENSE.md      | 3    |
      | notes.txt            | 1    |
      | users.csv            | 22   |
      | dump.sql.gz          | 1    |
    When it is listed
    Then the listed data flags are {"README": false, "docs/LICENSE.md": false, "notes.txt": true, "users.csv": true, "dump.sql.gz": true}
    And the listing is complete

  Scenario Outline: A file that is no archive has no listing
    Given users.csv packed as "<layers>"
    When it is listed
    Then it is no archive

    Examples:
      | layers |
      | none   |
      | gzip   |

  Scenario Outline: A <kind> lists at most MAX_LISTED files
    Given at most 2 files are listed
    And an archive "a.<kind>" holding:
      | name             | size |
      | __MACOSX/._a.csv | 4    |
      | a.csv            | 22   |
      | b.csv            | 22   |
    When it is listed
    Then the listed names are ["a.csv", "b.csv"]
    And the listing is complete
    Given an archive "a.<kind>" holding:
      | name             | size |
      | __MACOSX/._a.csv | 4    |
      | a.csv            | 22   |
      | b.csv            | 22   |
      | c.csv            | 66   |
    When it is listed
    Then the listed names are ["a.csv", "b.csv"]
    And the listing is not complete
    When "c.csv" in it is opened
    Then the data is that of "c.csv"
    When it is opened
    Then the member is "<read>"

    Examples:
      | kind    | read  |
      | zip     | c.csv |
      | tar     | a.csv |
      | 7z      | c.csv |
      | cpio    | c.csv |
      | cpio.gz | c.csv |

  Scenario Outline: A <kind> that is read through lists what begins in LIST_BYTES
    Given listing reads through at most 0 bytes
    And an archive "a.<kind>" holding:
      | name  | size |
      | a.csv | 22   |
      | b.csv | 22   |
    When it is listed
    Then the listed names are <names>
    And the listing is <complete>

    Examples:
      | kind    | names              | complete     |
      | tar     | ["a.csv"]          | not complete |
      | tar.gz  | ["a.csv"]          | not complete |
      | cpio.gz | ["a.csv"]          | not complete |
      | zip     | ["a.csv", "b.csv"] | complete     |
      | 7z      | ["a.csv", "b.csv"] | complete     |
      | cpio    | ["a.csv", "b.csv"] | complete     |

  Scenario: A tar packed 3 times is listed, 4 times is too many
    Given users.csv packed as "gzip+gzip+gzip+tar"
    When it is listed
    Then the listed names are ["README", "users.csv"]
    Given users.csv packed as "gzip+gzip+gzip+gzip+tar"
    When it is listed
    Then it is refused with "it is packed more than 4 times: there is a tar in it"
