NAME          SHAPE
OBJSENSE
 MAX
ROWS
 N  COST
 L  BANDL
 G  BANDG
 E  BANDP
 E  BANDN
 G  LOWER
 L  UPPER
 E  FIXEQ
COLUMNS
    MARK0000  'MARKER'                 'INTORG'
    z         COST                 3   BANDL                2
    z         BANDG               -1   BANDP                1
    z         BANDN                1   LOWER                1
    y         COST                -4   BANDG                3
    y         BANDL               -1   BANDN                2
    MARK0001  'MARKER'                 'INTEND'
    x         COST               0.5   BANDL              1.5
    x         BANDP               -2   BANDN                1
    x         UPPER            -0.25   FIXEQ                1
    w         LOWER                1   UPPER                2
RHS
    b         COST                -7   BANDL                3
    b         BANDG               -1   BANDP               -2
    b         BANDN                4   LOWER               -1
    b         UPPER               12   FIXEQ                1
RANGES
    r         BANDL               -2   BANDG                3
    r         BANDP                2   BANDN               -3
BOUNDS
 BV b         z
 LI b         y                   -2
 UI b         y                    3
 LO b         x                 -1.5
 UP b         x                    4
 FR b         w
ENDATA
