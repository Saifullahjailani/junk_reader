Feature: Dumps packed in any way, and those of pg_dump -Fc
  The SQL reader reads the lines of what is unpacked. A custom-format Postgres dump is
  read as the SQL that pg_restore writes of it, which runs nothing.

  Scenario Outline: A packed dump is read as it was
    Given a dump of users packed as "<packing>"
    When it is read
    Then the column "name" of "users" is ["alice", "bob"]

    Examples:
      | packing |
      | bz2     |
      | zip+gz  |
      | tar.xz  |
      | 7z      |
      | cpio    |

  Scenario Outline: A custom-format dump is read as the SQL pg_restore makes of it
    Given a pg_restore that writes the dump as SQL
    And a custom dump "backup.dump", <packed>
    When it is read
    Then the column "name" of "public.users" is ["Ada", "Zoë"]
    And pg_restore was given the dump unpacked, from its start
    And found "dialect" is "postgres"

    Examples:
      | packed  |
      | plain   |
      | gzipped |

  Scenario: A custom-format dump that pg_restore can't read is refused
    Given a pg_restore that writes the dump as SQL, then fails with "cut short"
    And a custom dump "backup.dump", plain
    When it is read
    Then reading is refused with "pg_restore can't read the dump: cut short"

  Scenario Outline: A custom-format dump needs pg_restore, found before it is unpacked
    Given no pg_restore
    And a custom dump "backup.dump", <packed>
    When it is read
    Then reading is refused with "pg_restore is needed for a custom-format Postgres dump"
    And nothing was unpacked for pg_restore

    Examples:
      | packed  |
      | plain   |
      | gzipped |

  Scenario: pg_restore is taken from the folders of the PATH, never the current one
    Given a pg_restore in the current folder, which is on the PATH as "."
    And a custom dump "backup.dump", plain
    When it is read
    Then reading is refused with "pg_restore is needed for a custom-format Postgres dump"

  Scenario: A reader who stops early stops pg_restore
    Given a pg_restore that writes rows without end
    And a custom dump "backup.dump", plain
    When one row is read and the stream is closed
    Then pg_restore has stopped

  Scenario: What pg_restore writes is held to the size limit, as a bomb may be in the dump
    Given a pg_restore that writes rows without end
    And the limit opening.ALWAYS_FINE is 1000000
    And a custom dump "backup.dump", plain
    When it is read
    Then reading is refused with "the output of pg_restore inflates past the size limit (a bomb?)"

  Scenario: A pg_restore that writes nothing for too long is stopped
    Given a pg_restore that writes nothing for 5 seconds
    And reads wait at most 0.5 seconds for pg_restore
    And a custom dump "backup.dump", plain
    When it is read, measured
    Then reading is refused with "pg_restore wrote nothing for 0.5 seconds"
    And reading took less than 3 seconds

  Scenario: Only the end of what pg_restore says is read, for the reason
    Given a pg_restore that says 20 MB, then fails with "cut short"
    And a custom dump "backup.dump", plain
    When what pg_restore writes is read, measured
    Then reading is refused with "pg_restore can't read the dump: cut short"
    And reading took at most 5 MB
