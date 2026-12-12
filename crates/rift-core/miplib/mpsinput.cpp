/**
 * @file mpsinput.cpp
 * @brief MPS reader class
 *
 * @author Domenico Salvagnin
 * @author Tobias Achterberg
 * @author Thorsten Koch
 */

#include "mpsinput.h"
#include "model.h"
#include <stdlib.h>
#include <string.h>
#include <ctype.h>
#include <math.h>
#include <assert.h>
#include <sstream>
#include <iostream>

#define MPS_MIN_LINELEN   80
#define MPS_MAX_NAMELEN   256
#define PATCH_CHAR        '\x1f'
#define BLANK             ' '
#define INFBOUND          1e20

namespace
{
class UnsupportedMps : public std::runtime_error
{
public:
   using std::runtime_error::runtime_error;
};
}

/* fill the line from \p pos up to column MPS_MIN_LINELEN with blanks. */
static
void clearFrom(
   char*                 buf,
   unsigned int          pos
   )
{
   for(unsigned int i = pos; i < MPS_MIN_LINELEN; ++i)
      buf[i] = BLANK;
   buf[MPS_MIN_LINELEN] = '\0';
}

/* change all blanks inside a field to #PATCH_CHAR. */
static
void patchField(
   char*                 buf,
   int                   beg,
   int                   end
   )
{
   while( (beg <= end) && (buf[end] == BLANK) )
      end--;

   while( (beg <= end) && (buf[beg] == BLANK) )
      beg++;

   for( int i = beg; i <= end; i++ )
      if( buf[i] == BLANK )
         buf[i] = PATCH_CHAR;
}

SyntaxError::SyntaxError(const char* line, int lineNumber)
{
   std::ostringstream out;
   out << "Syntax error in line " << lineNumber << ": " << line;
   msg = out.str();
}

const char* SyntaxError::what() const throw()
{
   return msg.c_str();
}

MpsInput::MpsInput(bool exact)
{
   section     = MPS_NAME;
   model       = NULL;
   gzfp        = NULL;
   lineno      = 0;
   isInteger   = false;
   isNewFormat = false;
   exactModel  = exact;
   unsupportedFeature = false;
   buf[0]      = '\0';
   f0          = NULL;
   f1          = NULL;
   f2          = NULL;
   f3          = NULL;
   f4          = NULL;
   f5          = NULL;
}

/* read a mps format data line and parse the fields. */
bool MpsInput::readLine()
{
   bool isMarker;
   bool isEmpty;
   char* nexttok;

   do
   {
      f0 = f1 = f2 = f3 = f4 = f5 = 0;
      isMarker = false;

      size_t len;
      do
      {
         z_off_t offset = gztell(gzfp);
         if (gzgets(gzfp, buf, sizeof(buf)) == NULL)
         {
            int error;
            const char* message = gzerror(gzfp, &error);
            if (error != Z_OK && error != Z_STREAM_END)
               throw std::runtime_error(message);
            return false;
         }
         ++lineno;
         len = gztell(gzfp) - offset;
         if (strlen(buf) != len || memchr(buf, PATCH_CHAR, len)
             || (len == sizeof(buf) - 1 && buf[len - 1] != '\n'))
            throw std::invalid_argument("invalid or overlong MPS card");
         char* first = buf + strspn(buf, " \t\r\n");
         if (*first != '*' && *first != '$')
            break;
      }
      while (true);

      /* Normalize line */
      for( unsigned int i = 0; i < len; i++ )
         if( (buf[i] == '\t') || (buf[i] == '\n') || (buf[i] == '\r') )
            buf[i] = BLANK;

      if( len < MPS_MIN_LINELEN )
         clearFrom(buf, len);

      assert(strlen(buf) >= MPS_MIN_LINELEN);

      /* Look for new section */
      if( *buf != BLANK )
      {
         f0 = strtok_r(&buf[0], " ", &nexttok);
         assert(f0 != 0);
         f1 = strtok_r(NULL, " ", &nexttok);
         f2 = strtok_r(NULL, " ", &nexttok);
         if (exactModel)
         {
            if (f1 != NULL && *f1 == '$')
               f1 = f2 = NULL;
            else if (f2 != NULL && *f2 == '$')
               f2 = NULL;

            const std::string header(f0);
            const bool name = header == "NAME";
            const bool objective = header == "OBJSENSE" || header == "OBJSEN" || header == "OBJNAME";
            const bool structural = header == "ROWS" || header == "COLUMNS" || header == "RHS"
                                 || header == "RANGES" || header == "BOUNDS" || header == "ENDATA";
            if (!(name || objective || structural))
               throw UnsupportedMps("unsupported MPS section: " + header);
            if ((structural && f1 != NULL) || (objective && f2 != NULL)
                || (name && f2 != NULL && strcmp(f2, "FREE")))
               throw UnsupportedMps("unsupported MPS header form: " + header);
            if (f2 != NULL)
            {
               const char* extra = strtok_r(NULL, " ", &nexttok);
               if (extra != NULL && *extra != '$')
                  throw UnsupportedMps("unsupported fields in MPS header: " + header);
            }
         }
         return true;
      }

      /* If we decide to use the new format we never revert this decision */
      if( !isNewFormat )
      {
         /* Test for fixed format comments */
         if( (buf[14] == '$') && (buf[13] == ' ') )
            clearFrom(buf, 14);
         else if( (buf[39] == '$') && (buf[38] == ' ') )
            clearFrom(buf, 39);

         /* Test for fixed format */
         int space = buf[12] | buf[13]
            | buf[22] | buf[23]
            | buf[36] | buf[37] | buf[38]
            | buf[47] | buf[48]
            | buf[61] | buf[62] | buf[63];

         if (space == BLANK)
         {
            /* Now we have space at the right positions.
             * But are there also the non space where they
             * should be ?
             */
            int number = isdigit(buf[24]) || isdigit(buf[25])
               || isdigit(buf[26]) || isdigit(buf[27])
               || isdigit(buf[28]) || isdigit(buf[29])
               || isdigit(buf[30]) || isdigit(buf[31])
               || isdigit(buf[32]) || isdigit(buf[33])
               || isdigit(buf[34]) || isdigit(buf[35]);

            /* len < 13 is handle ROW lines with embedded spaces
             * in the names correctly
             */
            bool row = section == MPS_ROWS || section == MPS_USERCUTS || section == MPS_LAZYCONS;
            bool fixedBound = section == MPS_BOUNDS && buf[3] == BLANK
                           && buf[14] != BLANK && (buf[13] == BLANK);
            if (number || (row && len < 13) || fixedBound || section == MPS_OBJNAME)
            {
               /* We assume fixed format, so we patch possible embedded spaces. */
               patchField(buf,  4, 12);
               patchField(buf, 14, 22);
               patchField(buf, 39, 47);
            }
            else
            {
               if( section == MPS_COLUMNS || section == MPS_RHS
                  || section == MPS_RANGES  || section == MPS_BOUNDS )
                  isNewFormat = true;
            }
         }
         else
         {
            isNewFormat = true;
         }
      }
      char* s = &buf[1];

      /* At this point it is not clear if we have a indicator field.
       * If there is none (e.g. empty) f1 will be the first name field.
       * If there is one, f2 will be the first name field.
       *
       * Initially comment marks '$' are only allowed in the beginning
       * of the 2nd and 3rd name field. We test all fields but the first.
       * This makes no difference, since if the $ is at the start of a value
       * field, the line will be errornous anyway.
       */
      do
      {
         if( NULL == (f1 = strtok_r(s, " ", &nexttok)) )
            break;

         if( (NULL == (f2 = strtok_r(NULL, " ", &nexttok))) || (*f2 == '$') )
         {
            f2 = 0;
            break;
         }
         if( !strcmp(f2, "'MARKER'") )
            isMarker = true;

         if( (NULL == (f3 = strtok_r(NULL, " ", &nexttok))) || (*f3 == '$') )
         {
            f3 = 0;
            break;
         }
         if( !strcmp(f3, "'MARKER'") )
            isMarker = true;

         if( (NULL == (f4 = strtok_r(NULL, " ", &nexttok))) || (*f4 == '$') )
         {
            f4 = 0;
            break;
         }
         if( (NULL == (f5 = strtok_r(NULL, " ", &nexttok))) || (*f5 == '$') )
            f5 = 0;
         else if (exactModel)
         {
            const char* extra = strtok_r(NULL, " ", &nexttok);
            if (extra != NULL && *extra != '$')
               throw UnsupportedMps("unsupported extra MPS card fields");
         }
      }
      while( false );

      if (isMarker)
      {
         const char* marker = f2 && !strcmp(f2, "'MARKER'") ? f3 : f4;
         if (section != MPS_COLUMNS || marker == NULL)
            throw SyntaxError(buf, lineno);
         if (exactModel && strcmp(marker, "'INTORG'") && strcmp(marker, "'INTEND'"))
            throw UnsupportedMps(std::string("unsupported MPS marker: ") + marker);
         if (!strcmp(marker, "'INTORG'") && !isInteger)
            isInteger = true;
         else if (!strcmp(marker, "'INTEND'") && isInteger)
            isInteger = false;
         else
            throw SyntaxError(buf, lineno);
      }

      /* check for empty lines */
      isEmpty = (f0 == NULL && f1 == NULL);
   }
   while( isMarker || isEmpty );

   return true;
}

/* Insert \p name as field 1 and shift all other fields up. */
void MpsInput::insertName(
   const char*     name,
   bool            second
   )
{
   assert(name != NULL);

   f5 = f4;
   f4 = f3;
   f3 = f2;

   if( second )
      f2 = name;
   else
   {
      f2 = f1;
      f1 = name;
   }
}

void MpsInput::readHeader()
{
   if (f0 == NULL)
      throw SyntaxError(buf, lineno);

   if (!strcmp(f0, "ROWS"))
      section = MPS_ROWS;
   else if (!strcmp(f0, "USERCUTS"))
      section = MPS_USERCUTS;
   else if (!strcmp(f0, "LAZYCONS"))
      section = MPS_LAZYCONS;
   else if (!strcmp(f0, "OBJSENSE") || !strcmp(f0, "OBJSEN"))
      section = MPS_OBJSEN;
   else if (!strcmp(f0, "OBJNAME"))
      section = MPS_OBJNAME;
   else
      throw SyntaxError(buf, lineno);
}

void MpsInput::readObjsen()
{
   if (f1 == NULL && (!readLine() || f0 != NULL || f1 == NULL))
      throw SyntaxError(buf, lineno);
   if (f2 != NULL)
      throw SyntaxError(buf, lineno);

   std::string sense(f1);
   for (char& ch : sense)
      ch = toupper(static_cast<unsigned char>(ch));
   if (sense == "MIN" || sense == "MINIMIZE")
      model->objSense = Model::MINIMIZE;
   else if (sense == "MAX" || sense == "MAXIMIZE")
      model->objSense = Model::MAXIMIZE;
   else
      throw SyntaxError(buf, lineno);
   if (!readLine())
      throw SyntaxError(buf, lineno);
   readHeader();
}

void MpsInput::readObjname()
{
   if (f1 == NULL && (!readLine() || f0 != NULL || f1 == NULL))
      throw SyntaxError(buf, lineno);
   if (f2 != NULL)
      throw SyntaxError(buf, lineno);
   model->objName = std::string(f1);
   if (!readLine())
      throw SyntaxError(buf, lineno);
   readHeader();
}

/* Process ROWS, USERCUTS, or LAZYCONS section. */
void MpsInput::readRows()
{
   while( readLine() )
   {
      if( f0 != NULL )
      {
         if( !strcmp(f0, "ROWS") )
            section = MPS_ROWS;
         else if( !strcmp(f0, "USERCUTS") )
            section = MPS_USERCUTS;
         else if( !strcmp(f0, "LAZYCONS") )
            section = MPS_LAZYCONS;
         else if( !strcmp(f0, "COLUMNS") )
            section = MPS_COLUMNS;
         else
            throw SyntaxError(buf, lineno);
         return;
      }

      if (f1 == NULL || strlen(f1) != 1 || f2 == NULL || f3 != NULL
          || model->getCons(f2) || freeRows.count(f2))
         throw SyntaxError(buf, lineno);
      if (*f1 == 'N')
      {
         freeRows.emplace(f2);
         if (model->objName.empty())
            model->objName = f2;
      }
      else
      {
         bool redundant = (section == MPS_USERCUTS);
         LinearConstraint::LinearType ctype;
         Rational clb; // default to zero
         Rational cub; // default to zero

         switch(*f1)
         {
         case 'G' :
            ctype = LinearConstraint::GREATER_THAN;
            cub = INFBOUND;
            break;
         case 'E' :
            ctype = LinearConstraint::EQUAL;
            break;
         case 'L' :
            ctype = LinearConstraint::LESS_THAN;
            clb = -INFBOUND;
            break;
         default :
            throw SyntaxError(buf, lineno);
         }

         model->pushCons(new LinearConstraint(f2, ctype, clb, cub, redundant));
      }
   }
   throw SyntaxError(buf, lineno);
}

/* Process COLUMNS section. */
void MpsInput::readCols()
{
   Var* var = NULL;
   while (readLine())
   {
      if (f0 != NULL)
      {
         if (isInteger)
            break;
         if (!strcmp(f0, "RHS"))
            section = MPS_RHS;
         else if (!strcmp(f0, "RANGES"))
            section = MPS_RANGES;
         else if (!strcmp(f0, "BOUNDS"))
            section = MPS_BOUNDS;
         else if (!strcmp(f0, "ENDATA"))
            section = MPS_ENDATA;
         else
            break;
         for (Constraint* cons : model->orderedConss)
            static_cast<LinearConstraint*>(cons)->combineCoefficients();
         return;
      }
      if (f1 == NULL || (f2 != NULL && f3 == NULL) || (f4 != NULL && f5 == NULL))
         break;
      if (var == NULL || var->name != f1)
         var = model->getVar(f1);
      if (var == NULL)
      {
         var = new Var(f1, isInteger ? Var::BINARY : Var::CONTINUOUS,
                       0.0, isInteger ? 1.0 : INFBOUND, 0.0);
         var->hasUpper = isInteger;
         model->pushVar(var);
      }
      else if (isInteger != (var->type != Var::CONTINUOUS))
         throw SyntaxError(buf, lineno);

      const auto addCoefficient = [&](const char* row, const char* value)
      {
         Rational coefficient;
         coefficient.fromString(value);
         if (model->objName == row)
            var->objCoef += coefficient;
         else if (auto* cons = static_cast<LinearConstraint*>(model->getCons(row)))
            cons->push(var, coefficient);
         else if (!freeRows.count(row))
            throw std::invalid_argument(std::string("unknown row: ") + row);
      };
      if (f2 != NULL)
         addCoefficient(f2, f3);
      if (f4 != NULL)
         addCoefficient(f4, f5);
   }
   throw SyntaxError(buf, lineno);
}

/* Process RHS section. */
void MpsInput::readRhs()
{
   std::string rhsname;
   std::set<std::string> assigned;
   while (readLine())
   {
      if (f0 != NULL)
      {
         if (!strcmp(f0, "RANGES"))
            section = MPS_RANGES;
         else if (!strcmp(f0, "BOUNDS"))
            section = MPS_BOUNDS;
         else if (!strcmp(f0, "ENDATA"))
            section = MPS_ENDATA;
         else
            break;
         return;
      }
      if ((f2 != NULL && f3 == NULL) || (f4 != NULL && f5 == NULL))
         insertName("_RHS_", false);
      if (f1 == NULL || f2 == NULL || f3 == NULL)
         break;
      if (rhsname.empty())
         rhsname = f1;
      if (rhsname != f1)
         throw UnsupportedMps("multiple RHS vectors");

      const auto assign = [&](const char* row, const char* text)
      {
         if (!assigned.emplace(row).second)
            throw std::invalid_argument(std::string("duplicate RHS value: ") + row);
         Rational value;
         value.fromString(text);
         if (auto* cons = static_cast<LinearConstraint*>(model->getCons(row)))
         {
            if (cons->hasLower()) cons->lhs = value;
            if (cons->hasUpper()) cons->rhs = value;
         }
         else if (model->objName == row)
            mult(model->objOffset, value, Rational(-1));
         else if (!freeRows.count(row))
            throw std::invalid_argument(std::string("unknown RHS row: ") + row);
      };
      assign(f2, f3);
      if (f4 != NULL)
         assign(f4, f5);
   }
   throw SyntaxError(buf, lineno);
}

/* Process RANGES section */
void MpsInput::readRanges()
{
   std::string rngname;
   Rational val;

   while( readLine() )
   {
      if( f0 != NULL )
      {
         if( !strcmp(f0, "BOUNDS") )
            section = MPS_BOUNDS;
         else if( !strcmp(f0, "INDICATORS") )
            section = MPS_INDICATORS;
         else if( !strcmp(f0, "SOS") )
            section = MPS_SOS;
         else if( !strcmp(f0, "ENDATA") )
            section = MPS_ENDATA;
         else
            break;
         return;
      }
      if( (f2 != NULL && f3 == NULL)
         || (f4 != NULL && f5 == NULL) )
         insertName("_RNG_", false);

      if( f1 == NULL || f2 == NULL || f3 == NULL )
         break;

      if (rngname.empty())
         rngname = f1;
      if (rngname != f1)
         throw UnsupportedMps("multiple RANGES vectors");

      /* The rules are:
       * Row Sign   LHS             RHS
       * ----------------------------------------
       *  G   +/-   rhs             rhs + |range|
       *  L   +/-   rhs - |range|   rhs
       *  E   +     rhs             rhs + range
       *  E   -     rhs + range     rhs
       * ----------------------------------------
       */
      if (rngname == f1)
      {
         val.fromString(f3);
         LinearConstraint* cons = static_cast<LinearConstraint*>(model->getCons(f2));
         if (cons == NULL)
            throw SyntaxError(buf, lineno);
         switch(cons->lintype)
         {
            case LinearConstraint::LESS_THAN:
               val.abs();
               sub(cons->lhs, cons->rhs, val);
               break;
            case LinearConstraint::GREATER_THAN:
               val.abs();
               add(cons->rhs, cons->lhs, val);
               break;
            case LinearConstraint::EQUAL:
               if (val.isPositive())
                  cons->rhs += val;
               else
                  cons->lhs += val;
               break;
            default:
               throw SyntaxError(buf, lineno);
         }
			cons->lintype = LinearConstraint::RANGED;
         if( f5 != NULL )
         {
            val.fromString(f5);
            LinearConstraint* cons = static_cast<LinearConstraint*>(model->getCons(f4));
            if (cons == NULL)
            throw SyntaxError(buf, lineno);
            switch(cons->lintype)
            {
               case LinearConstraint::LESS_THAN:
                  val.abs();
                  sub(cons->lhs, cons->rhs, val);
                  break;
               case LinearConstraint::GREATER_THAN:
                  val.abs();
                  add(cons->rhs, cons->lhs, val);
                  break;
               case LinearConstraint::EQUAL:
                  if (val.isPositive())
                     cons->rhs += val;
                  else
                     cons->lhs += val;
                  break;
               default:
                  throw SyntaxError(buf, lineno);
            }
				cons->lintype = LinearConstraint::RANGED;
         }
      }
   }
   throw SyntaxError(buf, lineno);
}

/* Process BOUNDS section. */
void MpsInput::readBounds()
{
   std::string bndname;
   while (readLine())
   {
      if (f0 != NULL)
      {
         if (strcmp(f0, "ENDATA"))
            break;
         section = MPS_ENDATA;
         return;
      }

      std::string type(f1);
      bool needsValue = type == "LO" || type == "UP" || type == "FX"
                     || type == "LI" || type == "UI";
      if (!needsValue && type != "FR" && type != "MI" && type != "PL" && type != "BV")
         throw UnsupportedMps("unsupported bound type: " + type);
      if ((needsValue && f3 != NULL && f4 == NULL)
          || (!needsValue && f2 != NULL && f3 == NULL))
         insertName("_BND_", true);
      if (f2 == NULL || f3 == NULL || (needsValue && f4 == NULL) || f5 != NULL)
         break;
      if (bndname.empty())
         bndname = f2;
      if (bndname != f2)
         throw UnsupportedMps("multiple BOUNDS vectors");

      Var* var = model->getVar(f3);
      if (var == NULL)
         throw std::invalid_argument(std::string("unknown bound variable: ") + f3);
      Rational value;
      if (f4 != NULL)
         value.fromString(f4);

      // Integer markers imply binary bounds only in the absence of explicit bounds.
      if (var->type == Var::BINARY && !var->explicitLower && !var->explicitUpper)
      {
         var->type = Var::INTEGER;
         var->hasUpper = false;
         var->ub = INFBOUND;
      }
      if (type == "LO" || type == "LI" || type == "FX" || type == "BV")
      {
         var->lb = type == "BV" ? Rational(0) : value;
         var->hasLower = true;
         var->explicitLower = true;
      }
      if (type == "UP" || type == "UI" || type == "FX" || type == "BV")
      {
         var->ub = type == "BV" ? Rational(1) : value;
         var->hasUpper = true;
         var->explicitUpper = true;
      }
      if (type == "MI" || type == "FR")
      {
         var->lb = -INFBOUND;
         var->hasLower = false;
         var->explicitLower = true;
      }
      if (type == "PL" || type == "FR")
      {
         var->ub = INFBOUND;
         var->hasUpper = false;
         var->explicitUpper = true;
      }
      if (type == "LI" || type == "UI" || type == "BV")
         var->type = Var::INTEGER;
   }
   throw SyntaxError(buf, lineno);
}

/* Process SOS section [non standard ILOG extension]. */
void MpsInput::readSOS()
{
   char sosname[MPS_MAX_NAMELEN] = { '\0' };
   int cnt = 0;

   while( readLine() )
   {
      if( f0 != NULL )
      {
         if( !strcmp(f0, "INDICATORS") )
            section = MPS_INDICATORS;
         else if( !strcmp(f0, "ENDATA") )
            section = MPS_ENDATA;
         else
            break;
         return;
      }

      if( f1 == NULL && f2 == NULL )
         break;

      /* check for new SOS set */
      int type = -1;
      if( !strcmp(f1, "S1") )
         type = 1;
      if( !strcmp(f1, "S2") )
         type = 2;

      if( type > 0 )
      {
         assert( type == 1 || type == 2 );
         if( f2 != NULL )
            (void)strncpy(sosname, f2, MPS_MAX_NAMELEN - 1);
         else
            (void)snprintf(sosname, MPS_MAX_NAMELEN, "SOS%d", ++cnt);
         /* create SOS constraint */
         if( type == 1 )
            model->pushCons(new SOSConstraint(sosname, SOSConstraint::TYPE_1));
         else if( type == 2 )
            model->pushCons(new SOSConstraint(sosname, SOSConstraint::TYPE_2));
      }
      else
      {
         SOSConstraint* cons = static_cast<SOSConstraint*>(model->getCons(sosname));
         assert( cons != NULL );
         /* add vars to SOS constraint */
         Var* var = model->getVar(f1);
         assert( var != NULL );
         cons->push(var);
      }
   }
   throw SyntaxError(buf, lineno);
}

/* Process INDICATORS section. */
void MpsInput::readIndicators()
{
   Rational ifval;
   Rational zero;
   Rational one(1);

   while( readLine() )
   {
      if( f0 != 0 )
      {
         if( !strcmp(f0, "SOS") )
            section = MPS_SOS;
         else if( !strcmp(f0, "ENDATA") )
            section = MPS_ENDATA;
         else
            break;
         return;
      }

      /* All indicator rows start with 'IF' */
      if (strcmp(f1, "IF")) throw SyntaxError(buf, lineno);

      /* These fields are mandatory */
      if( f2 == NULL || f3 == NULL || f4 == NULL ) throw SyntaxError(buf, lineno);

      /* Get indicator data */
      Var* ifvar = model->getVar(f3);
      assert( ifvar != NULL );
      ifval.fromString(f4);
      Constraint* thencons = model->getCons(f2);
      assert( thencons != NULL );
      assert( ifval == one || ifval == zero );

      /* Remove old constraint named 'f2' */
      model->removeCons(f2);

      /* Add indicator constraint */
      model->pushCons(new IndicatorConstraint(f2, ifvar, ifval == one, thencons));
   }
   throw SyntaxError(buf, lineno);
}

/* Read LP in "MPS File Format".
 *
 *  A specification of the MPS format can be found at
 *
 *  http://plato.asu.edu/ftp/mps_format.txt,
 *  ftp://ftp.caam.rice.edu/pub/people/bixby/miplib/mps_format,
 *
 *  and in the
 *
 *  ILOG CPLEX Reference Manual
 *
 *  This routine should read all valid MPS format files.
 *  What it will not do, is to find all cases where a file is ill formed.
 *  If this happens it may complain and read nothing or read "something".
 */

bool MpsInput::readMps(const char* filename, Model* destination)
{
   gzfp = gzopen(filename, "rb");
   if (gzfp == NULL)
   {
      std::cerr << "Cannot open MPS file: " << filename << '\n';
      return false;
   }
   model = destination;
   bool success = false;
   try
   {
      if (!readLine())
         throw SyntaxError(buf, lineno);
      if (f0 && !strcmp(f0, "NAME"))
      {
         if (f1 != NULL)
            model->modelName = f1;
         if (f2 && !strcmp(f2, "FREE"))
            isNewFormat = true;
         if (!readLine())
            throw SyntaxError(buf, lineno);
      }
      readHeader();
      bool hasSense = false;
      while (section == MPS_OBJSEN || section == MPS_OBJNAME)
      {
         if (section == MPS_OBJSEN && !hasSense)
         {
            hasSense = true;
            readObjsen();
         }
         else if (section == MPS_OBJNAME && model->objName.empty())
            readObjname();
         else
            throw SyntaxError(buf, lineno);
      }
      while (section == MPS_ROWS || section == MPS_USERCUTS || section == MPS_LAZYCONS)
         readRows();
      if (!model->objName.empty() && !freeRows.count(model->objName))
         throw std::invalid_argument("OBJNAME must identify an N row");
      if (section != MPS_COLUMNS)
         throw SyntaxError(buf, lineno);
      readCols();
      if (section == MPS_RHS)
         readRhs();
      if (section == MPS_RANGES)
         readRanges();
      if (section == MPS_BOUNDS)
         readBounds();
      if (section != MPS_ENDATA || readLine())
         throw SyntaxError(buf, lineno);
      for (Var* var : model->orderedVars)
      {
         if (!var->explicitLower && var->hasUpper && var->ub.isNegative())
         {
            var->lb = -INFBOUND;
            var->hasLower = false;
         }
      }
      success = true;
   }
   catch (const std::exception& error)
   {
      std::cerr << "MPS line " << lineno << ": " << error.what() << '\n';
      unsupportedFeature = dynamic_cast<const UnsupportedMps*>(&error) != NULL
                        || dynamic_cast<const std::range_error*>(&error) != NULL;
   }
   if (gzclose(gzfp) != Z_OK && success)
   {
      std::cerr << "Could not finish reading the MPS file\n";
      success = false;
   }
   gzfp = NULL;
   model = NULL;
   return success;
}
